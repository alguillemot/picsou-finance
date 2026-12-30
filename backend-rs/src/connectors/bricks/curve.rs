//! The contracts account's value before its first sync, drawn once from the wallet's operations.
//!
//! On a day, what a contract cost is its purchases less the capital that came back; a sold one is out
//! from the day of its last return. A royalty contract is worth its cost until its last purchase and
//! the first month Bricks still gives a brick price for (12 at most), then its value today brought back
//! to that month's price: a change of price older than the chart shows on its first month, since nothing dates it.
//!
//! Only the days before the oldest point are written: none read by a sync, typed or drawn already is
//! ever touched. Nothing is written when what the operations say a contract held costs is not what its
//! line says: a purchase missed would shift every day.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use rust_decimal::Decimal;

use super::Contract;
use super::sheets::product_named;
use super::wallet::{Hint, Operation};
use crate::db::DbHandle;
use crate::ledger::crowdfunding_loans::Product;
use crate::ledger::snapshots::{self, NewSnapshot};

/// What a contract took on a day, refunded purchases taken off, and the capital it gave back.
#[derive(Debug, Clone, Copy, Default)]
struct Flow {
    bought: Decimal,
    returned: Decimal,
}

type Flows = BTreeMap<NaiveDate, Flow>;

fn cost<'a>(flows: impl Iterator<Item = &'a Flow>) -> Decimal {
    flows.map(|flow| flow.bought - flow.returned).sum()
}

/// One contract's past, and what it is worth today when still held.
struct Past<'a> {
    flows: Flows,
    held: Option<&'a Contract>,
}

/// The account's value and cost at the end of a day.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Point {
    value: Decimal,
    cost: Decimal,
}

impl Past<'_> {
    fn on(&self, day: NaiveDate) -> Point {
        let done = self.flows.range(..=day).map(|(_, flow)| flow);
        let cost = cost(done).max(Decimal::ZERO);
        let Some(contract) = self.held else {
            // Whatever it was sold for, nothing is left after the last sale.
            let over = self
                .flows
                .keys()
                .next_back()
                .is_none_or(|last| *last <= day);
            let cost = if over { Decimal::ZERO } else { cost };
            return Point { value: cost, cost };
        };
        Point {
            value: self.priced(contract, day).unwrap_or(cost),
            cost,
        }
    }

    /// The bricks held at the price of `day`'s month. None before the chart or the last purchase, or
    /// for a bond, whose value is what is still lent.
    fn priced(&self, contract: &Contract, day: NaiveDate) -> Option<Decimal> {
        if product_named(contract.contract_type.as_deref()) != Some(Product::Royalty) {
            return None;
        }
        let (_, now) = contract.prices.last().filter(|(_, p)| !p.is_zero())?;
        let (_, then) = contract
            .prices
            .iter()
            .rfind(|(month, _)| *month <= day.with_day(1).unwrap_or(day))?;
        // Before the last purchase, or refund of one, how many of the bricks were held is unknown:
        // purchases differ in price. The price already tells the capital that came back.
        let (last, _) = self
            .flows
            .iter()
            .rfind(|(_, flow)| !flow.bought.is_zero())?;
        (*last <= day).then(|| (contract.value_eur * then / now).round_dp(2))
    }
}

/// Each contract's past, or why the curve cannot be drawn. `lines` are the contracts that have a line.
fn pasts<'a>(
    lines: &[&'a Contract],
    operations: &[Operation],
) -> Result<Vec<Past<'a>>, &'static str> {
    let mut flows: HashMap<&str, Flows> = HashMap::new();
    for operation in operations.iter().filter(|o| o.is_confirmed()) {
        let Some(id) = operation.property_id.as_deref() else {
            continue;
        };
        let Some(hint) = operation.hint() else {
            return Err("an operation on a contract is of an unknown kind");
        };
        if !matches!(hint, Hint::Purchase | Hint::Return) {
            continue;
        }
        let flow = flows
            .entry(id)
            .or_default()
            .entry(operation.day())
            .or_default();
        if hint == Hint::Purchase {
            flow.bought -= operation.value_eur;
        } else {
            flow.returned += operation.value_eur;
        }
    }
    let mut pasts = Vec::new();
    for contract in lines {
        let flows = flows
            .remove(contract.property_id.as_str())
            .unwrap_or_default();
        if cost(flows.values()).max(Decimal::ZERO) != contract.cost_eur {
            return Err("the operations do not make what a contract cost");
        }
        pasts.push(Past {
            flows,
            held: Some(contract),
        });
    }
    for flows in flows.into_values() {
        // Bought on its last day and nothing back since, it should have a line.
        if flows
            .values()
            .next_back()
            .is_some_and(|last| last.returned.is_zero() && last.bought > Decimal::ZERO)
        {
            return Err("a contract with no line was never sold");
        }
        pasts.push(Past { flows, held: None });
    }
    Ok(pasts)
}

/// Writes the days from the first purchase to the day before the account's oldest point.
pub(super) async fn draw(
    conn: &mut DbHandle<'_>,
    account_id: i64,
    lines: &[&Contract],
    operations: &[Operation],
    now: DateTime<Utc>,
) -> sqlx::Result<()> {
    let pasts = match pasts(lines, operations) {
        Ok(pasts) => pasts,
        Err(reason) => {
            tracing::warn!("Bricks contracts history not drawn, {reason} (account={account_id})");
            return Ok(());
        }
    };
    let first = pasts.iter().filter_map(|p| p.flows.keys().next()).min();
    let oldest = snapshots::find_by_account(&mut *conn, account_id)
        .await?
        .first()
        .map(|point| point.date);
    let (Some(first), Some(oldest)) = (first, oldest) else {
        return Ok(());
    };
    let mut points = Vec::new();
    for day in first.iter_days().take_while(|day| *day < oldest) {
        let point = pasts
            .iter()
            .map(|p| p.on(day))
            .fold(Point::default(), |a, b| Point {
                value: a.value + b.value,
                cost: a.cost + b.cost,
            });
        points.push(NewSnapshot::derived(
            account_id,
            day,
            point.value,
            point.cost,
        ));
    }
    let written = snapshots::insert_if_absent_batch(conn, &points, now).await?;
    if written > 0 {
        tracing::info!("Bricks drew {written} past days of the contracts (account={account_id})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(value: i64) -> Decimal {
        Decimal::from(value)
    }

    fn day(value: &str) -> NaiveDate {
        value.parse().unwrap()
    }

    fn operation(id: &str, kind: &str, on: &str, value: i64) -> Operation {
        serde_json::from_value(json!({
            "id": "o", "kind": kind, "status": "confirmed", "at": format!("{on}T10:00:00+00:00"),
            "valueEur": value, "propertyId": id, "propertyName": "Projet A", "contractType": null,
            "parts": null
        }))
        .unwrap()
    }

    fn held(kind: &str, value: i64, cost: i64, prices: &[(&str, i64)]) -> Contract {
        Contract {
            property_id: "p-1".to_owned(),
            name: "Projet A".to_owned(),
            refunded: false,
            value_eur: d(value),
            cost_eur: d(cost),
            contract_type: Some(kind.to_owned()),
            sheet: None,
            prices: prices.iter().map(|(on, p)| (day(on), d(*p))).collect(),
        }
    }

    fn on(pasts: &[Past<'_>], at: &str) -> (Decimal, Decimal) {
        let points = pasts.iter().map(|p| p.on(day(at)));
        points.fold((Decimal::ZERO, Decimal::ZERO), |(v, c), p| {
            (v + p.value, c + p.cost)
        })
    }

    #[test]
    fn a_royalty_is_worth_its_cost_then_its_bricks_at_the_months_price() {
        let contract = held(
            "royalty",
            1800,
            2000,
            &[("2018-06-01", 12), ("2018-07-01", 10), ("2018-08-01", 9)],
        );
        let operations = [
            operation("p-1", "primary_purchase", "2018-01-10", -1000),
            operation("p-1", "buying_deal", "2018-07-15", -1300),
            operation("p-1", "primary_purchase_refund", "2018-07-20", 300),
        ];
        let read = pasts(&[&contract], &operations).unwrap_or_default();
        for (at, value, cost) in [
            ("2018-01-09", 0, 0),
            ("2018-05-31", 1000, 1000),
            ("2018-07-14", 1000, 1000),
            ("2018-07-15", 2300, 2300),
            ("2018-07-20", 2000, 2000),
            ("2018-08-01", 1800, 2000),
            ("2018-09-20", 1800, 2000),
        ] {
            assert_eq!(on(&read, at), (d(value), d(cost)), "{at}");
        }
    }

    #[test]
    fn a_bond_is_worth_what_is_still_lent_and_a_sold_contract_nothing() {
        let contract = held("obligation", 700, 700, &[]);
        let operations = [
            operation("p-1", "primary_purchase", "2018-01-10", -1000),
            operation(
                "p-1",
                "obligation_principal_repayment_partial",
                "2018-03-01",
                300,
            ),
            operation("p-2", "primary_purchase", "2018-01-10", -500),
            operation("p-2", "selling_deal", "2018-02-01", 100),
            operation("p-2", "selling_deal", "2018-04-01", 300),
        ];
        let read = pasts(&[&contract], &operations).unwrap_or_default();
        for (at, value) in [
            ("2018-01-10", 1500),
            ("2018-02-01", 1400),
            ("2018-03-01", 1100),
            ("2018-04-01", 700),
        ] {
            assert_eq!(on(&read, at), (d(value), d(value)), "{at}");
        }
    }

    #[test]
    fn a_purchase_refunded_leaves_nothing_and_one_resold_the_same_day_stops_nothing() {
        let contract = held("royalty", 1000, 1000, &[("2018-01-01", 10)]);
        let operations = [
            operation("p-1", "primary_purchase", "2018-01-10", -500),
            operation("p-1", "primary_purchase_refund", "2018-02-10", 500),
            operation("p-1", "primary_purchase", "2018-03-10", -1000),
            operation("p-2", "primary_purchase", "2018-02-01", -1000),
            operation("p-2", "selling_deal", "2018-02-01", 900),
        ];
        let read = pasts(&[&contract], &operations).unwrap_or_default();
        for (at, value) in [
            ("2018-01-10", 500),
            ("2018-02-01", 500),
            ("2018-02-10", 0),
            ("2018-03-10", 1000),
        ] {
            assert_eq!(on(&read, at), (d(value), d(value)), "{at}");
        }
    }

    #[test]
    fn nothing_is_drawn_from_operations_that_do_not_make_the_lines() {
        let contract = held("royalty", 1000, 1000, &[]);
        let purchase = operation("p-1", "primary_purchase", "2018-01-10", -1000);
        let refused =
            |lines: &[&Contract], operations: &[Operation]| pasts(lines, operations).is_err();
        assert!(refused(&[&contract], &[]));
        assert!(refused(&[], std::slice::from_ref(&purchase)));
        let unknown = operation("p-1", "a_kind_to_come", "2018-02-01", 1);
        assert!(refused(&[&contract], &[purchase, unknown]));
    }
}
