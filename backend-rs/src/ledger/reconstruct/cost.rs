//! What the shares held today cost at the rates they were bought at (#1600): the same replay as
//! the past days (average cost, fees included), so today's point continues them.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::apply;
use crate::db::DbHandle;
use crate::error::AppResult;
use crate::ledger::manual_ledger::is_eur;
use crate::ledger::model::TransactionType;
use crate::ledger::prices::PriceRead;
use crate::ledger::transactions;

/// The shares the stored trades add up to in one ticker, and their cost in euros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Purchased {
    pub quantity: Decimal,
    pub cost_eur: Decimal,
}

/// The lines still held after the account's synced trades up to `through`, by ticker. The caller
/// compares the quantity with the one the provider reports: a split, a transfer or a missing trade
/// makes them differ. A line is left out when its cost is not known in euros at the day of each
/// purchase (no price, or a purchase stored in its own currency for want of a rate), or when more
/// shares were sold than bought since it last held none: the purchases that follow do not say what
/// the shares left cost.
pub async fn purchased_through(
    conn: &mut DbHandle<'_>,
    prices: &dyn PriceRead,
    account_id: i64,
    through: NaiveDate,
) -> AppResult<HashMap<String, Purchased>> {
    let mut trades = transactions::find_synced_by_account(&mut *conn, account_id, None).await?;
    trades.retain(|tx| {
        tx.date <= through
            && tx.quantity.is_some()
            && matches!(
                tx.tx_type,
                Some(TransactionType::Buy | TransactionType::Sell)
            )
    });
    // Stable, as in the replay of the past days: the trades of a day keep the order they came in.
    trades.sort_by_key(|tx| tx.date);

    let mut held = BTreeMap::new();
    let mut oversold: HashSet<String> = HashSet::new();
    for tx in &mut trades {
        let Some(ticker) = tx.ticker.clone() else {
            continue;
        };
        if !is_eur(&tx.native_currency) {
            // Today's rate is all there is for it: an unknown cost.
            tx.price_per_unit = None;
        }
        apply(&mut held, tx, prices).await?;
        let quantity = held.get(&ticker).map(|position| position.quantity);
        match quantity {
            Some(quantity) if quantity < Decimal::ZERO => {
                oversold.insert(ticker);
            }
            Some(quantity) if quantity.is_zero() => {
                oversold.remove(&ticker);
            }
            _ => {}
        }
    }
    Ok(held
        .into_iter()
        .filter(|(ticker, position)| {
            position.quantity > Decimal::ZERO && !oversold.contains(ticker)
        })
        .filter_map(|(ticker, position)| {
            let purchased = Purchased {
                quantity: position.quantity,
                cost_eur: position.cost_basis?,
            };
            Some((ticker, purchased))
        })
        .collect())
}
