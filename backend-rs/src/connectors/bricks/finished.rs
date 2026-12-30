//! The sheets of the contracts no longer held, made from the wallet's operations: Bricks closes the
//! page of a sold contract, but the wallet keeps every purchase, sale and revenue.
//!
//! Only from a history that makes the balance, and only for a contract it tells in full: what it
//! earned is final, so a figure that leaves something out would be wrong for good.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::Contract;
use super::sheets::{payment, product_named};
use super::wallet::{Hint, Operation};
use crate::ledger::crowdfunding_loans::{LoanRecord, Product, StoredLoan};

/// The contract each name stands for; None for a name two of them share.
fn by_name<'a>(
    contracts: &'a [Contract],
    operations: &'a [Operation],
) -> HashMap<&'a str, Option<&'a str>> {
    let traded = operations
        .iter()
        .filter_map(|o| Some((o.property_name.as_deref()?, o.property_id.as_deref()?)));
    let listed = contracts
        .iter()
        .map(|c| (c.name.as_str(), c.property_id.as_str()));
    let mut names: HashMap<&str, Option<&str>> = HashMap::new();
    for (name, id) in traded.chain(listed) {
        names
            .entry(name)
            .and_modify(|known| *known = known.filter(|other| *other == id))
            .or_insert(Some(id));
    }
    names
}

/// Whether nothing was ever put in the contract: its purchase was called off or refunded.
pub(super) fn called_off(id: &str, operations: &[Operation]) -> bool {
    let own: Vec<&Operation> = operations
        .iter()
        .filter(|o| o.property_id.as_deref() == Some(id))
        .collect();
    let done = || own.iter().filter(|o| o.is_confirmed());
    let invested: Decimal = done().map(|o| o.value_eur).sum();
    !own.is_empty()
        && !own.iter().any(|o| o.is_waiting())
        && done().all(|o| o.hint() == Some(Hint::Purchase))
        && invested.is_zero()
}

/// `stored` are the sheets already written: they may be alone to know the product, and the rate.
/// `kept` are the contracts the member keeps in an account of their own.
pub(super) fn records(
    contracts: &[Contract],
    kept: &HashSet<String>,
    operations: &[Operation],
    stored: &[StoredLoan],
) -> Vec<LoanRecord> {
    let running: HashSet<&str> = contracts
        .iter()
        .filter(|c| !c.refunded)
        .map(|c| c.property_id.as_str())
        .collect();
    let names = by_name(contracts, operations);
    // What each payout, which names its contracts but not their ids, brought to each of them.
    let mut shares: HashMap<&str, Vec<(NaiveDate, Decimal)>> = HashMap::new();
    let mut traded: BTreeMap<&str, Vec<&Operation>> = BTreeMap::new();
    for operation in operations {
        if let Some(id) = operation.property_id.as_deref() {
            traded.entry(id).or_default().push(operation);
            continue;
        }
        let of_contracts = operation.parts.is_some() || operation.property_name.is_some();
        let hint = operation.hint();
        let payout = hint == Some(Hint::Payout);
        // A tax or a fee is in no sheet.
        if !operation.is_confirmed() || hint == Some(Hint::Aside) || !(payout || of_contracts) {
            continue;
        }
        // Whose money this was is unknown when it is not a payout to contracts we can name: it may be
        // any contract's.
        let Some(parts) = operation.parts.as_deref().filter(|parts| {
            payout
                && parts
                    .iter()
                    .all(|p| names.contains_key(p.property_name.as_str()))
        }) else {
            return Vec::new();
        };
        for part in parts {
            shares
                .entry(part.property_name.as_str())
                .or_default()
                .push((operation.day(), part.value_eur));
        }
    }
    traded
        .into_iter()
        .filter(|(id, _)| !running.contains(id) && !kept.contains(*id))
        .filter_map(|(id, own)| {
            let known = stored.iter().find(|sheet| sheet.project_key == id);
            // The sheet's own first: another would be a second sheet beside it.
            let product = known
                .map(|sheet| sheet.product)
                .or_else(|| {
                    own.iter()
                        .find_map(|o| product_named(o.contract_type.as_deref()))
                })
                .or_else(|| {
                    let listed = contracts.iter().find(|c| c.property_id == id)?;
                    product_named(listed.contract_type.as_deref())
                })?;
            Some(LoanRecord {
                rate_percent: known.and_then(|sheet| sheet.rate_percent),
                ..record(id, product, &own, &names, &shares)?
            })
        })
        .collect()
}

fn record(
    id: &str,
    product: Product,
    own: &[&Operation],
    names: &HashMap<&str, Option<&str>>,
    shares: &HashMap<&str, Vec<(NaiveDate, Decimal)>>,
) -> Option<LoanRecord> {
    let mut invested = Decimal::ZERO;
    let mut returned = Decimal::ZERO;
    let mut first: Option<NaiveDate> = None;
    let mut last: Option<(NaiveDate, &str)> = None;
    let mut payments = Vec::new();
    let mut called: HashSet<&str> = HashSet::new();
    for operation in own {
        if let Some(name) = operation.property_name.as_deref() {
            called.insert(name);
            if last.is_none_or(|(day, _)| operation.day() >= day) {
                last = Some((operation.day(), name));
            }
        }
        if operation.is_waiting() {
            // Not over yet.
            return None;
        }
        if !operation.is_confirmed() {
            continue;
        }
        let (day, value) = (operation.day(), operation.value_eur);
        match operation.hint()? {
            Hint::Purchase => {
                invested -= value;
                first = Some(first.map_or(day, |known| known.min(day)));
            }
            Hint::Return => {
                returned += value;
                payments.push(payment(day, value, Decimal::ZERO));
            }
            Hint::Payout => payments.push(payment(day, Decimal::ZERO, value)),
            // Gross of tax and fees aside, as every sheet is.
            Hint::Aside => {}
        }
    }
    // Bought and never paid back, yet no longer listed: something is missing.
    if invested <= Decimal::ZERO || returned.is_zero() {
        return None;
    }
    for name in called {
        // Two contracts of one name: their revenues cannot be told apart.
        if names.get(name).copied().flatten() != Some(id) {
            return None;
        }
    }
    // Under every name it had, the list's included.
    for (name, _) in names.iter().filter(|(_, known)| **known == Some(id)) {
        payments.extend(
            shares
                .get(name)
                .into_iter()
                .flatten()
                .map(|(day, value)| payment(*day, Decimal::ZERO, *value)),
        );
    }
    payments.sort_by_key(|p| p.paid_on);
    Some(LoanRecord {
        product,
        project_key: id.to_owned(),
        name: last?.1.to_owned(),
        status: None,
        rate_percent: None,
        collected_on: first,
        maturity_on: None,
        invested_eur: invested,
        capital_repaid_eur: returned,
        repaid: true,
        late: false,
        instalments: payments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn operation(kind: &str, day: &str, value: &str, extra: Value) -> Operation {
        let mut operation = json!({
            "id": "o", "kind": kind, "status": "confirmed", "at": format!("{day}T10:00:00+00:00"),
            "valueEur": value, "propertyId": null, "propertyName": null, "contractType": null,
            "parts": null
        });
        operation
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(operation).unwrap()
    }

    fn on(id: &str, name: &str) -> Value {
        json!({ "propertyId": id, "propertyName": name })
    }

    /// Bought 1000, 50 of revenue, a fee, sold 900.
    fn history() -> Vec<Operation> {
        let mut purchase = on("p-1", "Projet A");
        purchase["contractType"] = json!("royalty");
        let parts = json!({ "parts": [
            { "propertyName": "Projet A", "valueEur": "50.00" },
            { "propertyName": "Projet B", "valueEur": "10.00" },
        ]});
        vec![
            operation("primary_purchase", "2018-01-01", "-1000.00", purchase),
            operation(
                "primary_purchase",
                "2018-01-01",
                "-100.00",
                on("p-2", "Projet B"),
            ),
            operation("recurring_revenue", "2018-02-01", "60.00", parts),
            operation(
                "secondary_purchase_fee",
                "2018-02-02",
                "-5.00",
                on("p-1", "Projet A"),
            ),
            operation(
                "selling_deal",
                "2018-03-01",
                "900.00",
                on("p-1", "Projet A"),
            ),
        ]
    }

    fn listed(id: &str, name: &str, refunded: bool) -> Contract {
        Contract {
            property_id: id.to_owned(),
            name: name.to_owned(),
            refunded,
            value_eur: Decimal::ZERO,
            cost_eur: Decimal::ZERO,
            contract_type: None,
            sheet: None,
            prices: Vec::new(),
        }
    }

    fn records_of(contracts: &[Contract], operations: &[Operation]) -> Vec<LoanRecord> {
        records(contracts, &HashSet::new(), operations, &[])
    }

    #[test]
    fn a_sold_contract_is_closed_with_its_purchase_its_sale_and_its_share_of_the_payouts() {
        let read = records_of(&[], &history());
        assert_eq!(read.len(), 1);
        let sheet = &read[0];
        assert_eq!(
            (sheet.project_key.as_str(), sheet.product),
            ("p-1", Product::Royalty)
        );
        assert!(sheet.repaid);
        assert_eq!(sheet.invested_eur, Decimal::from(1000));
        assert_eq!(sheet.capital_repaid_eur, Decimal::from(900));
        let interest: Decimal = sheet
            .instalments
            .iter()
            .filter_map(|p| p.interest_eur)
            .sum();
        assert_eq!(interest, Decimal::from(50));
        assert_eq!(sheet.instalments.len(), 2, "the fee is no payment");
    }

    #[test]
    fn a_refunded_contract_is_closed_and_a_running_one_is_not() {
        assert_eq!(
            records_of(&[listed("p-1", "Projet A", true)], &history()).len(),
            1
        );
        assert!(records_of(&[listed("p-1", "Projet A", false)], &history()).is_empty());
        // Paid under the name it is listed by since.
        let mut operations = history();
        let parts = json!({ "parts": [{ "propertyName": "Projet A bis", "valueEur": "5.00" }] });
        operations.push(operation("recurring_revenue", "2018-02-10", "5.00", parts));
        let sheet = &records_of(&[listed("p-1", "Projet A bis", true)], &operations)[0];
        assert_eq!(sheet.instalments.len(), 3);
    }

    #[test]
    fn nothing_is_closed_on_a_history_that_does_not_tell_it_all() {
        let with = |extra: Operation| {
            let mut operations = history();
            operations.push(extra);
            records_of(&[], &operations).len()
        };
        let own = || on("p-1", "Projet A");
        assert_eq!(
            with(operation("a_kind_to_come", "2018-04-01", "1.00", own())),
            0
        );
        let mut waiting = own();
        waiting["status"] = json!("waiting");
        assert_eq!(
            with(operation("selling_deal", "2018-04-01", "1.00", waiting)),
            0
        );
        // A payout without its shares may be any contract's.
        assert_eq!(
            with(operation(
                "recurring_revenue",
                "2018-04-01",
                "1.00",
                json!({})
            )),
            0
        );
        // A tax that names it is in no sheet.
        let tax = json!({ "propertyName": "Projet A" });
        assert_eq!(
            with(operation("withholding_tax", "2018-04-01", "-1.00", tax)),
            1
        );
        // Nor one of an unknown kind, or to a name no contract has.
        for (kind, name) in [
            ("a_kind_to_come", "Projet A"),
            ("recurring_revenue", "Projet Z"),
        ] {
            let parts = json!({ "parts": [{ "propertyName": name, "valueEur": "1.00" }] });
            assert_eq!(with(operation(kind, "2018-04-01", "1.00", parts)), 0);
        }
        // Another contract of the same name.
        assert!(records_of(&[listed("p-2", "Projet A", false)], &history()).is_empty());
        // Never sold.
        assert!(records_of(&[], &history()[..4]).is_empty());
    }

    #[test]
    fn a_gain_of_the_wallet_closes_nothing_less_and_a_contract_kept_by_hand_is_the_members() {
        let mut operations = history();
        operations.push(operation(
            "boosted_balance_gain",
            "2018-04-01",
            "1.00",
            json!({}),
        ));
        assert_eq!(records_of(&[], &operations).len(), 1);
        let kept = HashSet::from(["p-1".to_owned()]);
        assert!(records(&[], &kept, &operations, &[]).is_empty());
    }

    #[test]
    fn a_purchase_refunded_was_never_put_in() {
        let mut operations = history();
        operations.push(operation(
            "primary_purchase_refund",
            "2018-01-05",
            "400.00",
            on("p-1", "Projet A"),
        ));
        let sheet = &records_of(&[], &operations)[0];
        assert_eq!(sheet.invested_eur, Decimal::from(600));
        assert_eq!(sheet.capital_repaid_eur, Decimal::from(900));
    }

    #[test]
    fn a_purchase_called_off_or_refunded_was_never_held_and_a_sale_at_cost_was() {
        let purchase = |status: &str| {
            let mut extra = on("p-1", "Projet A");
            extra["status"] = json!(status);
            operation("primary_purchase", "2018-01-01", "-1000.00", extra)
        };
        let back = |kind| operation(kind, "2018-01-05", "1000.00", on("p-1", "Projet A"));
        assert!(called_off("p-1", &[purchase("canceled")]));
        assert!(called_off(
            "p-1",
            &[purchase("confirmed"), back("primary_purchase_refund")]
        ));
        for kept in [
            vec![],
            vec![purchase("confirmed")],
            vec![purchase("waiting")],
            vec![purchase("confirmed"), back("selling_deal")],
        ] {
            assert!(!called_off("p-1", &kept));
        }
    }

    #[test]
    fn a_contract_of_unknown_type_is_closed_only_when_its_sheet_tells_it() {
        let mut operations = history();
        operations[0].contract_type = None;
        assert!(records_of(&[], &operations).is_empty());
        let stored = StoredLoan {
            id: 1,
            provider: crate::ledger::crowdfunding_loans::Provider::Bricks,
            product: Product::Bond,
            project_key: "p-1".to_owned(),
            name: "Projet A".to_owned(),
            status: None,
            rate_percent: Some(Decimal::from(10)),
            collected_on: None,
            maturity_on: None,
            invested_eur: Decimal::from(1000),
            capital_repaid_eur: Decimal::ZERO,
            repaid: false,
            late: false,
            last_synced_at: chrono::DateTime::UNIX_EPOCH,
        };
        let sheet = &records(&[], &HashSet::new(), &operations, &[stored])[0];
        assert_eq!(sheet.product, Product::Bond);
        assert_eq!(sheet.rate_percent, Some(Decimal::from(10)));
    }
}
