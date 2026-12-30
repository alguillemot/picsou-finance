//! Each held contract's own sheet, beside its line (`ledger::crowdfunding_loans`): what was put in,
//! the capital that came back and every revenue paid.
//!
//! Its current value is not here: the line the sheet's `ticker` names has it. Bricks gives no
//! schedule, only the month of the next revenue, so nothing is ever scheduled and no day is made up.
//!
//! A contract Bricks says too little about has no sheet, or keeps the one it had, which then shows
//! its age: an unread revenue must not pass for one never paid.

use chrono::{DateTime, FixedOffset, NaiveDate};
use rust_decimal::Decimal;

use super::{Contract, ROYALTY, RawAmount};
use crate::ledger::crowdfunding_loans::{InstalmentRecord, LoanRecord, Product};
use crate::ledger::crowdfunding_schedule::PAID;

/// Bricks' own words, from public observations of other accounts.
const DEFAULT: &str = "repayment-default";
const LATE: [&str; 2] = ["repayment-delay", DEFAULT];

/// What a sheet needs beyond the line, once all of it could be read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Sheet {
    product: Product,
    status: Option<String>,
    rate_percent: Option<Decimal>,
    invested_on: Option<NaiveDate>,
    paid_eur: Decimal,
    payments: Vec<InstalmentRecord>,
}

fn paris(at: DateTime<FixedOffset>) -> NaiveDate {
    at.with_timezone(&chrono_tz::Europe::Paris).date_naive()
}

fn payment(row: &RawAmount, capital: Decimal, interest: Decimal) -> InstalmentRecord {
    InstalmentRecord {
        status: PAID.to_owned(),
        paid: true,
        paid_on: Some(paris(row.at)),
        amount_eur: Some(row.value_eur),
        capital_eur: Some(capital),
        interest_eur: Some(interest),
        ..InstalmentRecord::default()
    }
}

impl Sheet {
    /// None when the type, the amount paid, the revenues or the capital returned are unknown. The
    /// first is for a contract partly sold: its value would pass for what was put in.
    pub(super) fn read(details: &super::RawDetails) -> Option<Self> {
        // Bricks sells two contracts. One that is not a royalty lends money, whatever it is called.
        let product = if details.contract_type.as_deref()? == ROYALTY {
            Product::Royalty
        } else {
            Product::Bond
        };
        let (revenues, returned) = (
            details.revenues.as_ref()?,
            details.capital_returned.as_ref()?,
        );
        let paid_eur = details.cost_eur?;
        let mut payments: Vec<InstalmentRecord> = revenues
            .iter()
            .map(|r| payment(r, Decimal::ZERO, r.value_eur))
            .chain(
                returned
                    .iter()
                    .map(|r| payment(r, r.value_eur, Decimal::ZERO)),
            )
            .collect();
        payments.sort_by_key(|p| p.paid_on);
        Some(Self {
            product,
            status: details.status.clone(),
            // A royalty's return depends on the project: a rate would promise one.
            rate_percent: details.interest_rate.filter(|_| product == Product::Bond),
            invested_on: details.invested_at.map(paris),
            paid_eur,
            payments,
        })
    }
}

/// The sheet of a contract, its line's cost being what is still in it: what was paid less that is
/// the capital that came back. Not once it defaults: a bond's cost is its value, and one Bricks
/// marks down gave nothing back, so only the capital Bricks lists as returned counts.
pub(super) fn record(contract: &Contract) -> Option<LoanRecord> {
    let sheet = contract.sheet.as_ref()?;
    let invested = sheet.paid_eur.max(contract.cost_eur);
    let capital_repaid = if sheet.status.as_deref() == Some(DEFAULT) {
        let returned: Decimal = sheet.payments.iter().filter_map(|p| p.capital_eur).sum();
        returned.min(invested)
    } else {
        invested - contract.cost_eur
    };
    Some(LoanRecord {
        product: sheet.product,
        project_key: contract.property_id.clone(),
        name: contract.name.clone(),
        status: sheet.status.clone(),
        rate_percent: sheet.rate_percent,
        collected_on: sheet.invested_on,
        maturity_on: None,
        invested_eur: invested,
        capital_repaid_eur: capital_repaid,
        repaid: false,
        late: sheet.status.as_deref().is_some_and(|s| LATE.contains(&s)),
        instalments: sheet.payments.clone(),
    })
}
