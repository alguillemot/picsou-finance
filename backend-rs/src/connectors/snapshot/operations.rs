//! The operations of an account, written from a checked snapshot: the movements of a cash
//! account; on one that holds positions, its trades, what its positions paid or cost, and the
//! cash paid in or taken out. An operation is known by its id: a new one is booked, one sent
//! again with other figures is corrected in place, and nothing is ever removed. What the
//! member set by hand stays.
//!
//! A trade is filed under the line its position is stored as, and changes no position: the
//! lines of a synced account are the snapshot's `holdings`, never a sum of its trades. A
//! dividend, an interest, a tax or a fee that names its position is filed under that line too.
//! They count as the built-in brokers count theirs (`fortuneo::writer::is_internal`): income
//! stays in the budget, a tax or a fee of a securities account only moves money inside it.

use std::collections::HashMap;

use chrono::Days;
use serde::Serialize;

use rust_decimal::Decimal;

use super::model::{self, OperationType, SnapshotHolding, SnapshotTransaction};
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
    /// Sent again with another date, amount, label, counterparty or type, or as a trade with
    /// another line, quantity, price or fees: corrected in place.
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

/// `securities` says the account is a securities account, where a tax or a fee is paid from
/// what is invested and is no spending of the household.
fn meaning(kind: OperationType, securities: bool) -> Meaning {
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
            securities,
            Some((TAX_SLUG, CategoryKind::Expense)),
        ),
        OperationType::Fee => (Some(TransactionType::Fee), securities, None),
        OperationType::Other => (None, false, None),
        // A trade is no spending: its cash became a position, or came back from one.
        OperationType::Buy => (Some(TransactionType::Buy), true, None),
        OperationType::Sell => (Some(TransactionType::Sell), true, None),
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

/// What an operation says of its position, as the row keeps it: the line, and for a trade its
/// units, price and fees. All absent on an operation that names no position.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Trade {
    ticker: Option<String>,
    name: Option<String>,
    quantity: Option<Decimal>,
    price_per_unit: Option<Decimal>,
    fees: Option<Decimal>,
}

/// The line an operation is filed under is the one its position is stored as: the position's
/// own when the snapshot lists it, else what the operation says of the instrument (a position
/// sold out is no longer listed), through the same rule (`model::stored_ticker`).
fn trade_of(
    account_key: &str,
    operation: &SnapshotTransaction,
    holdings: &[SnapshotHolding],
) -> Trade {
    let Some(id) = operation.holding_id.as_deref() else {
        return Trade::default();
    };
    let held = holdings.iter().find(|held| held.id == id);
    let ticker = match held {
        Some(held) => held.stored_ticker(account_key),
        None => model::stored_ticker(
            account_key,
            id,
            operation.ticker.as_deref(),
            operation.isin.as_deref(),
        ),
    };
    let name = operation
        .name
        .as_deref()
        .or(held.map(|held| held.name.as_str()))
        .map(|name| name.trim().to_owned());
    Trade {
        ticker: Some(ticker),
        name,
        quantity: operation.quantity.map(|quantity| quantity.0),
        price_per_unit: operation.unit_price.map(|price| price.0),
        fees: operation.fees.map(|fees| fees.0),
    }
}

fn new_row(
    target: Target<'_>,
    account: &Account,
    operation: &SnapshotTransaction,
    trade: Trade,
    ctx: &CategorizationContext,
) -> NewTransaction {
    let meaning = meaning(
        operation.operation_type,
        account.account_type.is_investment(),
    );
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
    row.ticker = trade.ticker;
    row.name = trade.name;
    row.quantity = trade.quantity;
    row.price_per_unit = trade.price_per_unit;
    row.fees = trade.fees;
    if operation.operation_type.is_trade() {
        // Neither a merchant nor a category: the member's rules read spending, not trades.
        return row;
    }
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

/// Whether the stored row already says what the operation says. An operation that names no
/// position says nothing of the line: the one Picsou recognised by itself on a dividend
/// (`wealth::dividends::receipt`) is no difference.
fn says_the_same(stored: &Transaction, operation: &SnapshotTransaction, trade: &Trade) -> bool {
    let named = trade.ticker.is_some();
    let stored_trade = Trade {
        ticker: stored.ticker.clone().filter(|_| named),
        name: stored.name.clone().filter(|_| named),
        quantity: stored.quantity,
        price_per_unit: stored.price_per_unit,
        fees: stored.fees,
    };
    stored.date == operation.date
        && stored.amount == operation.amount.0
        && stored.description == operation.description.trim()
        && stored.counterparty == counterparty_of(operation)
        && stored.kind.as_deref() == Some(operation.operation_type.as_str())
        && stored_trade == *trade
}

/// Writes the operations of `account`, in the caller's transaction. `holdings` are the
/// positions the snapshot lists for it, which say where a trade is filed.
pub(super) async fn write(
    conn: &mut DbHandle<'_>,
    target: Target<'_>,
    account: &Account,
    operations: &[SnapshotTransaction],
    holdings: &[SnapshotHolding],
    ctx: &CategorizationContext,
    now: chrono::DateTime<chrono::Utc>,
) -> JobResult<OperationsWritten> {
    let account_key = account.external_account_id.as_deref().unwrap_or_default();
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
        let trade = trade_of(account_key, operation, holdings);
        let Some(row) = stored.remove(&operation.external_id) else {
            fresh.push(new_row(target, account, operation, trade, ctx));
            written.created += 1;
            continue;
        };
        if says_the_same(&row, operation, &trade) {
            written.unchanged += 1;
        } else if linked.contains(&row.id) {
            written.skipped_linked += 1;
        } else {
            let securities = account.account_type.is_investment();
            correct(
                conn,
                target.member_id,
                securities,
                row,
                operation,
                trade,
                ctx,
            )
            .await?;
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
    securities: bool,
    mut row: Transaction,
    operation: &SnapshotTransaction,
    trade: Trade,
    ctx: &CategorizationContext,
) -> JobResult<()> {
    let before = row.clone();
    let meaning = meaning(operation.operation_type, securities);
    if operation.operation_type.is_trade() {
        // A trade has neither a merchant nor a category to keep or to work out again.
        row.date = operation.date;
        row.amount = operation.amount.0;
        row.description = operation.description.trim().to_owned();
        row.counterparty = counterparty_of(operation);
        row.kind = Some(operation.operation_type.as_str().to_owned());
        row.tx_type = meaning.tx_type;
        row.budget_neutral = meaning.budget_neutral;
        row.ticker = trade.ticker;
        row.name = trade.name;
        row.quantity = trade.quantity;
        row.price_per_unit = trade.price_per_unit;
        row.fees = trade.fees;
        transactions::update_synced(&mut *conn, &row, before.category_id).await?;
        return Ok(());
    }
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
    // The line follows the position the operation names. When it names none, a line Picsou
    // recognised by itself stays, and what a trade left behind goes with the trade.
    if trade.ticker.is_some() || before.quantity.is_some() {
        row.ticker = trade.ticker;
        row.name = trade.name;
    }
    row.quantity = None;
    row.price_per_unit = None;
    row.fees = None;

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
    // The row was read a moment ago: a category the member filed since then is theirs.
    transactions::update_synced(&mut *conn, &row, before.category_id).await?;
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
    let read_category = leg.category_id;
    leg.category_id = None;
    leg.ai_suggested_category_id = None;
    leg.ai_confidence = None;
    categorize::auto_categorize(&mut leg, ctx);
    transactions::update_synced(&mut *conn, &leg, read_category).await?;
    Ok(())
}
