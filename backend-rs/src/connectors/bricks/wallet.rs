//! The wallet's operations as transactions on its account, one per operation, so they add up to the
//! balance. Bricks gives each a stable id: one already stored is not written again.
//!
//! Nothing is imported unless the sidecar says the whole history makes the balance. Only a
//! `confirmed` operation is written; one Bricks calls off after confirming it (a purchase within
//! its withdrawal period) is taken out again.
//!
//! A purchase, a resale or capital that comes back moves money between the wallet and a contract:
//! neither spending nor income. What a resale earned is read on the contract, not here. An unknown
//! kind is a plain line, left to the member's rules.

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;

use super::WALLET_ID;
use super::sheets::paris;
use crate::AppState;
use crate::connectors::sidecar::JobResult;
use crate::db::DbHandle;
use crate::ledger::model::Account;
use crate::ledger::sidecar::SidecarTransaction;
use crate::ledger::sidecar_import::{self, SidecarProvider};
use crate::ledger::{accounts, categorize, reconstruct, transactions};

const CONFIRMED: &str = "confirmed";
const WAITING: &str = "waiting";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Operation {
    id: String,
    kind: String,
    status: String,
    at: DateTime<FixedOffset>,
    pub(super) value_eur: Decimal,
    pub(super) property_id: Option<String>,
    pub(super) property_name: Option<String>,
    pub(super) contract_type: Option<String>,
    pub(super) parts: Option<Vec<Part>>,
}

/// What an operation is to the contract it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hint {
    /// A purchase, or the refund of one called off.
    Purchase,
    /// Capital that comes back.
    Return,
    Payout,
    /// A tax, a fee, or a gain of the wallet's own.
    Aside,
}

impl Operation {
    pub(super) fn is_confirmed(&self) -> bool {
        self.status == CONFIRMED
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.status == WAITING
    }

    /// The day in Paris.
    pub(super) fn day(&self) -> NaiveDate {
        paris(self.at)
    }

    /// None for a kind we do not know.
    pub(super) fn hint(&self) -> Option<Hint> {
        let (_, filed) = known(&self.kind)?;
        Some(match (self.kind.as_str(), filed) {
            ("primary_purchase_refund" | "primary_refund_property_not_financed", _) => {
                Hint::Purchase
            }
            (_, Some("LOAN")) if self.value_eur.is_sign_negative() => Hint::Purchase,
            (_, Some("LOAN")) => Hint::Return,
            ("boosted_balance_gain", _) => Hint::Aside,
            (_, Some("INCOME")) => Hint::Payout,
            _ => Hint::Aside,
        })
    }
}

/// A contract's share of a payout.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Part {
    pub(super) property_name: String,
    pub(super) value_eur: Decimal,
}

/// What a kind is called, in Bricks' own words where its export has them, and the hint the shared
/// import files it by. The kinds of bonds come from public observations of other accounts.
fn known(kind: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match kind {
        "recurring_revenue" => ("Revenus reversés", Some("INCOME")),
        "revenue_obligation_coupon" => ("Coupon", Some("INCOME")),
        "boosted_balance_gain" => ("Gain du solde boosté", Some("INCOME")),
        "withholding_tax" => ("Retenue à la source", Some("TAX")),
        "primary_purchase" | "primary_purchase_with_refund" => ("Achat de bricks", Some("LOAN")),
        "primary_purchase_refund" | "primary_refund_property_not_financed" => {
            ("Remboursement d'achat de bricks", Some("LOAN"))
        }
        "buying_deal" => ("Achat marketplace", Some("LOAN")),
        "selling_deal" => ("Vente marketplace", Some("LOAN")),
        "secondary_purchase_fee" => ("Frais d'achat marketplace", None),
        "revenue_property_partial_resale" => ("Revente d'un lot", Some("LOAN")),
        "obligation_principal_repayment_partial" => ("Remboursement partiel", Some("LOAN")),
        "obligation_principal_repayment_final" => ("Remboursement final", Some("LOAN")),
        "company_investment" | "company_internal_fundraise_purchase" => {
            ("Investissement dans la société Bricks", Some("LOAN"))
        }
        "refund_company_investment"
        | "refund_partial_company_investment"
        | "company_internal_fundraise_refund" => (
            "Remboursement d'investissement dans la société Bricks",
            Some("LOAN"),
        ),
        "topup_card" => ("Crédit par carte", Some("TRANSFER")),
        "topup_wire" => ("Crédit par virement", Some("TRANSFER")),
        "withdrawal" => ("Retrait", Some("TRANSFER")),
        "refer_legacy" | "refer_referee" => ("Prime de parrainage", None),
        _ => return None,
    })
}

fn describe(operation: &Operation) -> String {
    let what = known(&operation.kind).map_or_else(
        || operation.kind.replace('_', " "),
        |(label, _)| label.to_owned(),
    );
    let on = match (&operation.property_name, operation.parts.as_deref()) {
        (Some(name), _) => Some(name.clone()),
        (None, Some([only])) => Some(only.property_name.clone()),
        (None, Some(parts)) if !parts.is_empty() => Some(format!("{} projets", parts.len())),
        _ => None,
    };
    on.map_or(what.clone(), |on| format!("{what} · {on}"))
}

/// The confirmed operations as the shared import takes them, dated by the day in Paris.
fn rows(operations: &[Operation]) -> Vec<SidecarTransaction> {
    operations
        .iter()
        .filter(|o| o.is_confirmed())
        .map(|o| SidecarTransaction {
            external_id: Some(o.id.clone()),
            date: Some(o.day()),
            description: Some(describe(o)),
            amount: Some(o.value_eur),
            counterparty: None,
            kind: known(&o.kind).and_then(|(_, hint)| hint).map(str::to_owned),
            currency: Some("EUR".to_owned()),
        })
        .collect()
}

/// Imports the operations on the wallet's account and draws its past days from them.
/// `operations` is None when the sidecar could not read them; `reconciled` is what it says of
/// them.
pub(super) async fn import(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    member_id: i64,
    operations: Option<&[Operation]>,
    reconciled: bool,
    balance_eur: Decimal,
) -> JobResult<()> {
    let Some(operations) = operations else {
        return Ok(());
    };
    if !reconciled {
        tracing::warn!(
            "Bricks wallet operations do not add up to the balance: none imported \
             (member={member_id})"
        );
        return Ok(());
    }
    // A wallet soft-deleted or kept by hand was not written back: its operations are not either.
    let Some(account) = accounts::find_by_external_id_and_member(&mut *conn, WALLET_ID, member_id)
        .await?
        .filter(|a| !a.is_kept_by_hand())
    else {
        return Ok(());
    };
    let now = state.clock.now();
    let knowledge_base = state.ledger.knowledge_base_on(&mut *conn).await?;
    let context = categorize::load_context_on(&mut *conn, knowledge_base, member_id, now).await?;
    let removed = remove_called_off(conn, member_id, account.id, operations).await?;
    let inserted = sidecar_import::import(
        conn,
        &account,
        &rows(operations),
        &context,
        SidecarProvider::Bricks,
        now,
    )
    .await?;
    if inserted + removed > 0 {
        tracing::info!(
            "Bricks imported {inserted} wallet transactions and removed {removed} called off \
             (account={})",
            account.id
        );
    }
    draw_past(state, conn, &account, balance_eur, state.clock.today()).await
}

/// Takes out what an earlier import wrote and Bricks no longer confirms.
async fn remove_called_off(
    conn: &mut DbHandle<'_>,
    member_id: i64,
    account_id: i64,
    operations: &[Operation],
) -> JobResult<usize> {
    let called_off: Vec<String> = operations
        .iter()
        .filter(|o| !o.is_confirmed())
        .map(|o| o.id.clone())
        .collect();
    if called_off.is_empty() {
        return Ok(0);
    }
    let mut removed = 0;
    for stored in transactions::stored_external_ids(&mut *conn, member_id, &called_off).await? {
        if stored.account_id == account_id {
            transactions::delete(&mut *conn, stored.id).await?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Why the wallet's past must not be drawn from its stored transactions, if so: they have to start
/// from an empty wallet and never leave it below zero. One edited or deleted by hand, or a debit
/// still pending, would shift every day before it.
fn refusal(
    mut entries: Vec<(NaiveDate, Decimal)>,
    balance: Decimal,
    today: NaiveDate,
) -> Option<&'static str> {
    entries.sort_by_key(|(day, _)| *day);
    // Dated in Paris, one can be of tomorrow where the application runs further west.
    if entries.last().is_some_and(|(day, _)| *day > today) {
        return Some("an operation is dated after today");
    }
    if entries.iter().map(|(_, amount)| *amount).sum::<Decimal>() != balance {
        return Some("the stored transactions do not make the balance");
    }
    let mut running = Decimal::ZERO;
    let mut days = entries.chunk_by(|a, b| a.0 == b.0);
    days.any(|day| {
        running += day.iter().map(|(_, amount)| *amount).sum::<Decimal>();
        running < Decimal::ZERO
    })
    .then_some("the wallet goes below zero")
}

async fn draw_past(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    account: &Account,
    balance_eur: Decimal,
    today: NaiveDate,
) -> JobResult<()> {
    let ledger = transactions::find_synced_by_account(&mut *conn, account.id, None).await?;
    let entries = ledger.iter().map(|t| (t.date, t.amount)).collect();
    if let Some(reason) = refusal(entries, balance_eur, today) {
        tracing::warn!(
            "Bricks wallet history not rebuilt, {reason} (account={})",
            account.id
        );
        return Ok(());
    }
    let now: DateTime<Utc> = state.clock.now();
    reconstruct::reconstruct(
        conn,
        account,
        &*state.ledger.prices,
        balance_eur,
        today,
        now,
        state.clock.zone(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn operation(kind: &str, status: &str, extra: serde_json::Value) -> Operation {
        let mut value = json!({
            "id": "o-1", "kind": kind, "status": status, "at": "2018-01-01T23:30:00+00:00",
            "valueEur": "-10.00", "propertyId": null, "propertyName": null, "parts": null
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    fn d(value: i64) -> Decimal {
        Decimal::from(value)
    }

    fn day(value: &str) -> NaiveDate {
        value.parse().unwrap()
    }

    #[test]
    fn only_confirmed_operations_are_written_on_their_day_in_paris() {
        let operations = [
            operation("withdrawal", "confirmed", json!({})),
            operation("topup_card", "declined", json!({ "id": "o-2" })),
            operation("withdrawal", "waiting", json!({ "id": "o-3" })),
        ];
        let rows = rows(&operations);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].date, Some(day("2018-01-02")));
        assert_eq!(rows[0].kind.as_deref(), Some("TRANSFER"));
    }

    #[test]
    fn a_line_names_its_contract_or_how_many_and_an_unknown_kind_is_a_plain_line() {
        let part = |name: &str| json!({ "propertyName": name, "valueEur": "1.00" });
        let label = |kind, extra| describe(&operation(kind, "confirmed", extra));
        assert_eq!(
            label("buying_deal", json!({ "propertyName": "Projet A" })),
            "Achat marketplace · Projet A"
        );
        assert_eq!(
            label(
                "recurring_revenue",
                json!({ "parts": [part("Projet A"), part("Projet B")] })
            ),
            "Revenus reversés · 2 projets"
        );
        assert_eq!(
            label("recurring_revenue", json!({ "parts": [part("Projet A")] })),
            "Revenus reversés · Projet A"
        );
        let unknown = operation("a_kind_to_come", "confirmed", json!({}));
        assert_eq!(describe(&unknown), "a kind to come");
        assert_eq!(rows(&[unknown])[0].kind, None);
    }

    #[test]
    fn the_past_is_refused_when_the_transactions_cannot_explain_the_balance() {
        let (first, second) = (day("2018-01-01"), day("2018-01-02"));
        let refused = |entries, balance| refusal(entries, d(balance), second).is_some();
        assert!(!refused(vec![(second, d(-40)), (first, d(100))], 60));
        assert!(!refused(vec![(first, d(-40)), (first, d(100))], 60));
        assert!(refused(vec![(first, d(100))], 60));
        assert!(refused(vec![(first, d(-40)), (second, d(100))], 60));
        // The day in Paris can be ahead of the application's.
        assert!(refusal(vec![(second, d(100))], d(100), first).is_some());
    }
}
