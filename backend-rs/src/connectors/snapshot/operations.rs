//! The operations of a cash account, written from a checked snapshot. An operation is known by
//! its id: a new one is booked, one sent again with other figures is corrected in place, and
//! nothing is ever removed. What the member set by hand stays.

use std::collections::HashMap;

use chrono::Days;
use serde::Serialize;

use super::model::{OperationType, SnapshotTransaction};
use super::source::Target;
use crate::connectors::sidecar::JobResult;
use crate::db::DbHandle;
use crate::ledger::categorize::{
    self, CAPITAL_INCOME_SLUG, CategorizationContext, TAX_SLUG, TRANSFER_SLUG,
};
use crate::ledger::model::{Account, CategoryKind, NewTransaction, Transaction, TransactionType};
use crate::ledger::transfers::{self, MAX_DAY_GAP};
use crate::ledger::{accounts, liabilities, transactions};

/// What became of the operations of one account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationsWritten {
    pub created: usize,
    /// Sent again with another date, amount, label, counterparty or type: corrected in place.
    pub updated: usize,
    pub unchanged: usize,
    /// Changed by the source, but a peer loan is built on the stored one: left as it is.
    pub skipped_linked: usize,
}

impl OperationsWritten {
    /// Whether the ledger moved, so the passes that follow an import have something to read.
    pub fn changed(&self) -> bool {
        self.created + self.updated > 0
    }
}

/// How a type counts: the row's own type, whether it stays out of the budget, and the category
/// it settles over the member's rules.
struct Meaning {
    tx_type: Option<TransactionType>,
    budget_neutral: bool,
    category: Option<(&'static str, CategoryKind)>,
}

fn meaning(kind: OperationType) -> Meaning {
    let transfer = Some((TRANSFER_SLUG, CategoryKind::Transfer));
    let capital_income = Some((CAPITAL_INCOME_SLUG, CategoryKind::Income));
    let (tx_type, budget_neutral, category) = match kind {
        // Untyped, so transfer pairing can find its other leg.
        OperationType::Transfer => (None, false, transfer),
        // No account holds the other leg: out of the budget, and so out of pairing.
        OperationType::Investment => (None, true, transfer),
        OperationType::Interest => (Some(TransactionType::Interest), false, capital_income),
        OperationType::Dividend => (Some(TransactionType::Dividend), false, capital_income),
        OperationType::Tax => (
            Some(TransactionType::Fee),
            false,
            Some((TAX_SLUG, CategoryKind::Expense)),
        ),
        OperationType::Fee => (Some(TransactionType::Fee), false, None),
        OperationType::Other => (None, false, None),
    };
    Meaning {
        tx_type,
        budget_neutral,
        category,
    }
}

/// The category the type settles, when the member has it.
fn settled_category(meaning: &Meaning, ctx: &CategorizationContext) -> Option<i64> {
    let (slug, kind) = meaning.category?;
    ctx.categories_by_slug
        .get(slug)
        .filter(|category| category.kind == kind)
        .map(|category| category.id)
}

/// The dedup key of an operation, as the sidecar imports write theirs: `<source>:<id>`.
fn stored_key(target: Target<'_>, id: &str) -> String {
    format!("{}:{id}", target.id_prefix.trim_end_matches('_'))
}

fn new_row(
    target: Target<'_>,
    account: &Account,
    operation: &SnapshotTransaction,
    ctx: &CategorizationContext,
) -> NewTransaction {
    let meaning = meaning(operation.operation_type);
    let mut row = NewTransaction::new(
        account.id,
        operation.date,
        operation.description.trim(),
        operation.amount.0,
    );
    row.counterparty = counterparty_of(operation);
    row.kind = Some(operation.operation_type.as_str().to_owned());
    row.external_id = Some(operation.external_id.clone());
    row.external_transaction_id = Some(stored_key(target, &operation.external_id));
    row.tx_type = meaning.tx_type;
    row.budget_neutral = meaning.budget_neutral;
    categorize::auto_categorize(&mut row, ctx);
    if let Some(category) = settled_category(&meaning, ctx) {
        row.category_id = Some(category);
    }
    row
}

fn counterparty_of(operation: &SnapshotTransaction) -> Option<String> {
    operation
        .counterparty
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// Whether the stored row already says what the operation says.
fn says_the_same(stored: &Transaction, operation: &SnapshotTransaction) -> bool {
    stored.date == operation.date
        && stored.amount == operation.amount.0
        && stored.description == operation.description.trim()
        && stored.counterparty == counterparty_of(operation)
        && stored.kind.as_deref() == Some(operation.operation_type.as_str())
}

/// Writes the operations of `account`, in the caller's transaction.
pub(super) async fn write(
    conn: &mut DbHandle<'_>,
    target: Target<'_>,
    account: &Account,
    operations: &[SnapshotTransaction],
    ctx: &CategorizationContext,
    now: chrono::DateTime<chrono::Utc>,
) -> JobResult<OperationsWritten> {
    let mut written = OperationsWritten::default();
    let mut stored: HashMap<String, Transaction> =
        transactions::find_synced_by_account(&mut *conn, account.id, None)
            .await?
            .into_iter()
            .filter_map(|row| Some((row.external_id.clone()?, row)))
            .collect();
    let corrected: Vec<i64> = operations
        .iter()
        .filter_map(|operation| stored.get(&operation.external_id))
        .map(|row| row.id)
        .collect();
    let linked = liabilities::linked_transaction_ids(&mut *conn, &corrected).await?;
    let mut fresh = Vec::new();
    for operation in operations {
        let Some(row) = stored.remove(&operation.external_id) else {
            fresh.push(new_row(target, account, operation, ctx));
            written.created += 1;
            continue;
        };
        if says_the_same(&row, operation) {
            written.unchanged += 1;
        } else if linked.contains(&row.id) {
            written.skipped_linked += 1;
        } else {
            correct(conn, target.member_id, row, operation, ctx).await?;
            written.updated += 1;
        }
    }
    transactions::insert_batch(conn, &fresh, now).await?;
    Ok(written)
}

/// Corrects a stored operation in place. The source is the authority on its own operation; the
/// member is on what they set: a category chosen by hand stays, and so does a merchant that is
/// not the one the label gives by itself.
async fn correct(
    conn: &mut DbHandle<'_>,
    member_id: i64,
    mut row: Transaction,
    operation: &SnapshotTransaction,
    ctx: &CategorizationContext,
) -> JobResult<()> {
    let before = row.clone();
    let meaning = meaning(operation.operation_type);
    let merchant_by_hand = {
        let mut automatic = before.clone();
        automatic.merchant_label = None;
        automatic.merchant_brand_id = None;
        categorize::enrich(&mut automatic, &ctx.knowledge_base);
        (&automatic.merchant_label, automatic.merchant_brand_id)
            != (&before.merchant_label, before.merchant_brand_id)
    };
    row.date = operation.date;
    row.amount = operation.amount.0;
    row.description = operation.description.trim().to_owned();
    row.counterparty = counterparty_of(operation);
    row.kind = Some(operation.operation_type.as_str().to_owned());
    row.tx_type = meaning.tx_type;
    row.budget_neutral = meaning.budget_neutral;

    let moved = (before.date, before.amount) != (row.date, row.amount) || before.kind != row.kind;
    let was_transfer = match before.category_id {
        Some(id) => !transfers::transfer_category_ids(&mut *conn, &[id])
            .await?
            .is_empty(),
        None => false,
    };
    // The category follows the type; one the member chose follows nothing.
    if !row.category_manual && (before.kind != row.kind || (moved && was_transfer)) {
        row.category_id = None;
        row.ai_suggested_category_id = None;
        row.ai_confidence = None;
        categorize::auto_categorize(&mut row, ctx);
        if let Some(category) = settled_category(&meaning, ctx) {
            row.category_id = Some(category);
        }
    } else if !merchant_by_hand {
        categorize::enrich(&mut row, &ctx.knowledge_base);
    }
    if merchant_by_hand {
        row.merchant_label.clone_from(&before.merchant_label);
        row.merchant_brand_id = before.merchant_brand_id;
    }
    transactions::update(&mut *conn, &row).await?;
    if moved && was_transfer && !before.category_manual {
        release_other_leg(conn, member_id, &before, ctx).await?;
    }
    Ok(())
}

/// A transfer that moved leaves its other leg without a counterpart: that leg goes back to the
/// member's rules, and the pairing that follows an import takes both again if they still match.
/// Only a single automatic candidate is released; with none or several, nothing says which row
/// was the pair: nothing is changed, and the log says so.
async fn release_other_leg(
    conn: &mut DbHandle<'_>,
    member_id: i64,
    before: &Transaction,
    ctx: &CategorizationContext,
) -> JobResult<()> {
    let others: Vec<i64> = accounts::find_visible_by_member(&mut *conn, member_id)
        .await?
        .into_iter()
        .map(|account| account.id)
        .filter(|id| *id != before.account_id)
        .collect();
    let gap = Days::new(MAX_DAY_GAP);
    let candidates: Vec<Transaction> = transactions::find_by_accounts_between(
        &mut *conn,
        &others,
        before.date - gap,
        before.date + gap,
    )
    .await?
    .into_iter()
    .filter(|leg| {
        leg.amount == -before.amount
            && leg
                .native_currency
                .eq_ignore_ascii_case(&before.native_currency)
            && !leg.category_manual
            && !leg.budget_neutral
    })
    .collect();
    let categories: Vec<i64> = candidates
        .iter()
        .filter_map(|leg| leg.category_id)
        .collect();
    let transfer = transfers::transfer_category_ids(&mut *conn, &categories).await?;
    let mut paired = candidates
        .into_iter()
        .filter(|leg| leg.category_id.is_some_and(|id| transfer.contains(&id)));
    let (Some(mut leg), None) = (paired.next(), paired.next()) else {
        // Not silent: the member may have a transfer left without its counterpart to refile.
        tracing::warn!(
            "A corrected transfer has no single other leg to free: none was changed \
             (member={member_id}, account={})",
            before.account_id
        );
        return Ok(());
    };
    leg.category_id = None;
    leg.ai_suggested_category_id = None;
    leg.ai_confidence = None;
    categorize::auto_categorize(&mut leg, ctx);
    transactions::update(&mut *conn, &leg).await?;
    Ok(())
}
