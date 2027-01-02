//! La Première Brique's two exports as the snapshot the backend imports. The Rust counterpart of
//! `services/premiere-brique-auth/export_parser.py`: same checks, same ids, same answer.
//!
//! The portfolio export has three sheets, each a note line, a header line, then rows: the loans in
//! property operations, the loans in rental products, and every instalment. The wallet export has
//! one, a row per operation since the account opened. Columns are found by their header.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::LazyLock;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;

use super::PARIS;
use crate::connectors::premiere_brique::project_key;
use crate::ledger::bank_import::sha256_hex;
use crate::transfer::finary::xlsx::{self, Cell, Sheet};

const NAME_MAX_LENGTH: usize = 200;
const STATUS_MAX_LENGTH: usize = 60;
const LABEL_MAX_LENGTH: usize = 200;
/// Far above any member's loans; it also keeps the sums within `Decimal`.
const AMOUNT_LIMIT: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);

const OPERATION_SHEET: &str = "Mes prêts - Opération";
const RENTAL_SHEET: &str = "Mes prêts - Locatif";
const SCHEDULE_SHEET: &str = "Mes revenus";

const COLLECTED_ON: &str = "Date de collecte (JJ/MM/AAAA)";
const PROJECT: &str = "Nom du projet";
const STATUS: &str = "Statut";
const INVESTED: &str = "Montant investi (€)";

const SCHEDULE_PROJECT: &str = "Projet";
const SCHEDULE_CAPITAL_OWED: &str = "Capital restant dû avant paiement (€)";
const SCHEDULE_DUE: &str = "Date d'échéance (JJ/MM/AAAA)";
const SCHEDULE_TYPE: &str = "Type de projet";
const SCHEDULE_NUMBER: &str = "Échéance";
const SCHEDULE_AMOUNT: &str = "Montant à payer (€)";
const SCHEDULE_INTEREST: &str = "Part des intérêts / coupon (€)";
const SCHEDULE_CAPITAL: &str = "Part du capital (€)";
const SCHEDULE_BONUS: &str = "Part du bonus (€)";
const SCHEDULE_PENALTY: &str = "Part de la pénalité (€)";
const SCHEDULE_EXTENSION: &str = "Prolongation ?";
const SCHEDULE_PAID_ON: &str = "Date de paiement (JJ/MM/AAAA)";

const WALLET_NATURE: &str = "Nature de la transaction";
const WALLET_METHOD: &str = "Moyen de paiement";
const WALLET_AMOUNT: &str = "Montant";
const WALLET_EXECUTED: &str = "Date d’exécution";

const REPAID_STATUSES: [&str; 4] = ["remboursée", "remboursé", "terminée", "terminé"];
const SCHEDULED_STATUS: &str = "programmée";
const PAID_STATUS: &str = "payée";
const LATE_MARKER: &str = "retard";
const SUCCEEDED_STATUS: &str = "réussi";

/// The wallet's natures, most specific first: the kind, and the project and instalment number
/// when the label names them.
static WALLET_KINDS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        (
            "SUBSCRIPTION_CANCELLED",
            r"^annulation de la souscription au projet (?P<project>.+)$",
        ),
        (
            "SUBSCRIPTION_CANCELLED",
            r"^remboursement de la souscription au projet (?P<project>.+)$",
        ),
        ("SUBSCRIPTION", r"^souscription au projet (?P<project>.+)$"),
        (
            "REPAYMENT",
            r"^remboursement mensualité n\D{0,3}(?P<number>\d+) liée au projet (?P<project>.+)$",
        ),
        (
            "REPAYMENT",
            r"^remboursement\b.*?\b(?:au|du) projet (?P<project>.+)$",
        ),
        ("CSG_CRDS", r"^csg\s*/\s*crds$"),
        ("INCOME_TAX", r"^prélèvement ir$"),
        ("TOP_UP", r"^crédit du compte$"),
        ("WALLET_INTEREST", r"^intérêts du solde rémunéré$"),
        ("GIFT_CODE", r"^rémunération code cadeau\b"),
        ("WITHDRAWAL", r"^retrait\b"),
    ]
    .into_iter()
    .map(|(kind, pattern)| {
        let pattern = Regex::new(&format!("(?i){pattern}")).expect("static regex");
        (kind, pattern)
    })
    .collect()
});

/// Spaces allowed anywhere in the amount, which the page's tags may cut at any digit, and nothing
/// numeric before it: the last piece alone would pass for the balance.
static BALANCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^\d\s.,-])\s*(-?[\d\s.]*\d(?:\s*,(?:\s*\d){1,2})?)\s*€")
        .expect("static regex")
});

/// An export this reader cannot trust: the sidecar error code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportError {
    FormatChanged,
    InvalidData,
    Incomplete,
}

impl ExportError {
    pub fn code(self) -> &'static str {
        match self {
            Self::FormatChanged => "UPSTREAM_FORMAT_CHANGED",
            Self::InvalidData => "INVALID_DATA",
            Self::Incomplete => "PORTFOLIO_INCOMPLETE",
        }
    }
}

type Parsed<T> = Result<T, ExportError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Kind {
    Operation,
    Rental,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loan {
    pub loan_id: String,
    pub kind: Kind,
    pub name: String,
    pub status: String,
    pub collected_on: Option<NaiveDate>,
    pub maturity_on: Option<NaiveDate>,
    pub rate_percent: Option<Decimal>,
    pub invested_eur: Decimal,
    pub capital_repaid_eur: Decimal,
    pub value_eur: Decimal,
    pub repaid: bool,
    pub late: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instalment {
    pub project: String,
    pub kind: Kind,
    pub number: Option<u32>,
    pub status: String,
    pub paid: bool,
    pub due_on: Option<NaiveDate>,
    pub paid_on: Option<NaiveDate>,
    pub amount_eur: Option<Decimal>,
    pub capital_owed_before_eur: Option<Decimal>,
    pub interest_eur: Option<Decimal>,
    pub capital_eur: Option<Decimal>,
    pub bonus_eur: Option<Decimal>,
    pub penalty_eur: Option<Decimal>,
    pub extended: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Portfolio {
    pub loans: Vec<Loan>,
    pub instalments: Vec<Instalment>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletOperation {
    pub operation_id: String,
    pub kind: &'static str,
    pub label: String,
    pub project: Option<String>,
    pub instalment_number: Option<u32>,
    pub method: Option<String>,
    pub amount_eur: Decimal,
    pub status: String,
    pub succeeded: bool,
    pub executed_at: DateTime<FixedOffset>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSubscription {
    pub project: String,
    pub amount_eur: Decimal,
    pub subscribed_at: DateTime<FixedOffset>,
    pub operation_ids: Vec<String>,
}

// ─── Cells ──────────────────────────────────────────────────────────────────

type Row = BTreeMap<u32, Cell>;

/// The rows below a sheet's header line, read by column name.
struct Table<'a> {
    columns: HashMap<String, u32>,
    rows: Vec<&'a Row>,
}

/// A cell's text; an error for one the workbook does not hold (a dangling shared string, a number
/// no `Decimal` can carry, a formula never computed). A formula is read by its stored result, and
/// an error cell by its code (`#REF!`), which no field takes for a value: read as blank, either
/// would count as zero.
fn text_of(cell: Option<&Cell>) -> Parsed<String> {
    match cell {
        None | Some(Cell::Other(None)) => Ok(String::new()),
        Some(Cell::Text(Some(text)) | Cell::Other(Some(text)) | Cell::Formula(Some(text))) => {
            Ok(text.trim().to_owned())
        }
        Some(Cell::Number(Some(number))) => Ok(number.value.normalize().to_string()),
        Some(Cell::Text(None) | Cell::Number(None) | Cell::Formula(None)) => {
            Err(ExportError::FormatChanged)
        }
    }
}

fn is_blank(row: &Row) -> bool {
    row.values().all(|cell| match cell {
        Cell::Other(None) => true,
        Cell::Text(Some(text)) | Cell::Other(Some(text)) | Cell::Formula(Some(text)) => {
            text.trim().is_empty()
        }
        _ => false,
    })
}

impl<'a> Table<'a> {
    /// The header is the first line, among the first five, with every required column. A sheet
    /// with nothing in it is an empty table; one with rows and no such header changed format.
    fn read(sheet: Option<&'a Sheet>, required: &[&str]) -> Parsed<Self> {
        let rows: Vec<&Row> = sheet.into_iter().flat_map(Sheet::rows).collect();
        if rows.iter().all(|row| is_blank(row)) {
            return Ok(Self {
                columns: HashMap::new(),
                rows: Vec::new(),
            });
        }
        for (index, row) in rows.iter().take(5).enumerate() {
            let mut columns = HashMap::new();
            for (position, cell) in *row {
                let name = text_of(Some(cell))?;
                if !name.is_empty() {
                    columns.insert(name, *position);
                }
            }
            if required.iter().all(|name| columns.contains_key(*name)) {
                let body = rows[index + 1..]
                    .iter()
                    .filter(|row| !is_blank(row))
                    .copied()
                    .collect();
                return Ok(Self {
                    columns,
                    rows: body,
                });
            }
        }
        Err(ExportError::FormatChanged)
    }

    fn text(&self, row: &Row, name: &str) -> Parsed<String> {
        text_of(self.columns.get(name).and_then(|column| row.get(column)))
    }

    /// A cell every row must fill.
    fn required(&self, row: &Row, name: &str) -> Parsed<String> {
        self.text(row, name).and_then(|text| {
            Some(text)
                .filter(|t| !t.is_empty())
                .ok_or(ExportError::FormatChanged)
        })
    }

    fn amount(&self, row: &Row, name: &str) -> Parsed<Decimal> {
        amount(&self.text(row, name)?)
    }

    fn optional_amount(&self, row: &Row, name: &str) -> Parsed<Option<Decimal>> {
        let text = self.text(row, name)?;
        if text.is_empty() {
            return Ok(None);
        }
        amount(&text).map(Some)
    }

    fn date(&self, row: &Row, name: &str) -> Parsed<Option<NaiveDate>> {
        let text = self.text(row, name)?;
        if text.is_empty() {
            return Ok(None);
        }
        // `%d` and `%Y` also take fewer digits; LPB writes them all.
        if text.len() != 10 {
            return Err(ExportError::FormatChanged);
        }
        NaiveDate::parse_from_str(&text, "%d/%m/%Y")
            .map(Some)
            .map_err(|_| ExportError::FormatChanged)
    }
}

/// An amount to the cent: a number (`1234.5`) or French text (`1 234,50 €`).
fn amount(text: &str) -> Parsed<Decimal> {
    let mut digits: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '€')
        .collect();
    if digits.contains(',') {
        digits = digits.replace('.', "").replace(',', ".");
    }
    Decimal::from_str(&digits)
        .ok()
        .filter(|value| value.abs() < AMOUNT_LIMIT)
        .map(|value| {
            let mut cents = value.round_dp(2);
            cents.rescale(2);
            cents
        })
        .ok_or(ExportError::FormatChanged)
}

/// An instalment's rank, which the workbook may hold as the number 3 or the text "3.0".
fn instalment_number(text: &str) -> Parsed<Option<u32>> {
    if text.is_empty() {
        return Ok(None);
    }
    Decimal::from_str(text)
        .ok()
        .filter(|number| number.fract().is_zero())
        .and_then(|number| number.to_u32())
        .map(Some)
        .ok_or(ExportError::FormatChanged)
}

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn short_hash(key: &str) -> String {
    sha256_hex(key)[..24].to_owned()
}

// ─── Portfolio ──────────────────────────────────────────────────────────────

/// The columns that differ from one kind of loan to the other.
struct LoanColumns {
    rate: &'static str,
    capital: &'static str,
    end: &'static str,
}

const OPERATION_COLUMNS: LoanColumns = LoanColumns {
    rate: "Taux annuel total (%)",
    capital: "Dont capital (€)",
    end: "Date de remboursement maximale (JJ/MM/AAAA)",
};
const RENTAL_COLUMNS: LoanColumns = LoanColumns {
    rate: "Rendement cible annuel (%)",
    capital: "Dont capital remboursé (€)",
    end: "Date de fin prévisionnelle (JJ/MM/AAAA)",
};

fn loans(sheet: Option<&Sheet>, kind: Kind) -> Parsed<Vec<Loan>> {
    let columns = match kind {
        Kind::Operation => OPERATION_COLUMNS,
        Kind::Rental => RENTAL_COLUMNS,
    };
    let table = Table::read(sheet, &[PROJECT, STATUS, INVESTED, columns.capital])?;
    let mut loans: Vec<Loan> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for row in &table.rows {
        let project = table.required(row, PROJECT)?;
        let status = table.required(row, STATUS)?;
        let invested = table.amount(row, INVESTED)?;
        let repaid = table
            .optional_amount(row, columns.capital)?
            .unwrap_or_default();
        if invested < Decimal::ZERO || repaid < Decimal::ZERO {
            return Err(ExportError::InvalidData);
        }
        let collected_on = table.date(row, COLLECTED_ON)?;
        let maturity_on = table.date(row, columns.end)?;
        let rate_percent = table.optional_amount(row, columns.rate)?;
        // The export carries no loan id: a loan is its product, project and collection date.
        let loan_id = short_hash(&format!(
            "{}|{}|{}",
            match kind {
                Kind::Operation => "OPERATION",
                Kind::Rental => "RENTAL",
            },
            project.to_lowercase(),
            collected_on.map(|d| d.to_string()).unwrap_or_default()
        ));
        let position = *positions.entry(loan_id.clone()).or_insert_with(|| {
            loans.push(Loan {
                loan_id,
                kind,
                name: cut(&project, NAME_MAX_LENGTH),
                status: cut(&status, STATUS_MAX_LENGTH),
                collected_on,
                maturity_on,
                rate_percent,
                invested_eur: Decimal::new(0, 2),
                capital_repaid_eur: Decimal::new(0, 2),
                value_eur: Decimal::new(0, 2),
                repaid: false,
                late: false,
            });
            loans.len() - 1
        });
        // Two subscriptions to the same project on the same day are one loan.
        loans[position].invested_eur += invested;
        loans[position].capital_repaid_eur += repaid;
    }
    for loan in &mut loans {
        let status = loan.status.to_lowercase();
        loan.repaid = REPAID_STATUSES.contains(&status.as_str());
        loan.late = status.contains(LATE_MARKER);
        if !loan.repaid {
            loan.value_eur = (loan.invested_eur - loan.capital_repaid_eur).max(Decimal::new(0, 2));
        }
    }
    Ok(loans)
}

/// Per project, the capital owed before its next scheduled instalment, and the overdue projects:
/// one with a scheduled instalment due before `today` is late, whatever its loan's status says
/// (LPB keeps "Finalisée" on a project that misses a payment).
fn schedule(
    sheet: Option<&Sheet>,
    today: NaiveDate,
) -> Parsed<(HashMap<String, Decimal>, HashSet<String>)> {
    let table = Table::read(
        sheet,
        &[
            SCHEDULE_PROJECT,
            STATUS,
            SCHEDULE_CAPITAL_OWED,
            SCHEDULE_DUE,
        ],
    )?;
    let mut next: HashMap<String, (NaiveDate, Decimal)> = HashMap::new();
    let mut overdue = HashSet::new();
    for row in &table.rows {
        if table.text(row, STATUS)?.to_lowercase() != SCHEDULED_STATUS {
            continue;
        }
        let project = table.required(row, SCHEDULE_PROJECT)?.to_lowercase();
        let (Some(due), Some(owed)) = (
            table.date(row, SCHEDULE_DUE)?,
            table.optional_amount(row, SCHEDULE_CAPITAL_OWED)?,
        ) else {
            return Err(ExportError::FormatChanged);
        };
        if due < today {
            overdue.insert(project.clone());
        }
        let entry = next.entry(project).or_insert((due, owed));
        if due < entry.0 {
            *entry = (due, owed);
        }
    }
    let owed = next.into_iter().map(|(project, (_, owed))| (project, owed));
    Ok((owed.collect(), overdue))
}

/// Every instalment of the schedule sheet, paid or scheduled, gross of tax. It names its project
/// and rank, not a loan: two subscriptions to one project share its schedule.
fn instalments(sheet: Option<&Sheet>) -> Parsed<Vec<Instalment>> {
    let table = Table::read(sheet, &[SCHEDULE_PROJECT, STATUS, SCHEDULE_DUE])?;
    table
        .rows
        .iter()
        .map(|row| {
            let status = table.required(row, STATUS)?;
            let rental = table
                .text(row, SCHEDULE_TYPE)?
                .to_lowercase()
                .starts_with("locatif");
            Ok(Instalment {
                project: cut(&table.required(row, SCHEDULE_PROJECT)?, NAME_MAX_LENGTH),
                kind: if rental {
                    Kind::Rental
                } else {
                    Kind::Operation
                },
                number: instalment_number(&table.text(row, SCHEDULE_NUMBER)?)?,
                // "Payée", and any paid variant ("Payée en retard").
                paid: status.to_lowercase().starts_with(PAID_STATUS),
                status: cut(&status, STATUS_MAX_LENGTH),
                due_on: table.date(row, SCHEDULE_DUE)?,
                paid_on: table.date(row, SCHEDULE_PAID_ON)?,
                amount_eur: table.optional_amount(row, SCHEDULE_AMOUNT)?,
                capital_owed_before_eur: table.optional_amount(row, SCHEDULE_CAPITAL_OWED)?,
                interest_eur: table.optional_amount(row, SCHEDULE_INTEREST)?,
                capital_eur: table.optional_amount(row, SCHEDULE_CAPITAL)?,
                bonus_eur: table.optional_amount(row, SCHEDULE_BONUS)?,
                penalty_eur: table.optional_amount(row, SCHEDULE_PENALTY)?,
                extended: table.text(row, SCHEDULE_EXTENSION)?.to_lowercase() == "oui",
            })
        })
        .collect()
}

/// Every loan and instalment. `Incomplete` when a running loan's capital owed differs from its
/// project's next scheduled instalment: LPB's own two sheets disagree. A late loan's schedule no
/// longer says what is owed, so late loans are left out of that check.
pub fn parse_portfolio(data: &[u8], today: NaiveDate) -> Parsed<Portfolio> {
    let workbook = xlsx::read(data).map_err(|_| ExportError::FormatChanged)?;
    let (Some(operations), Some(revenues)) = (
        workbook.sheet(OPERATION_SHEET),
        workbook.sheet(SCHEDULE_SHEET),
    ) else {
        return Err(ExportError::FormatChanged);
    };
    let mut all = loans(Some(operations), Kind::Operation)?;
    all.extend(loans(workbook.sheet(RENTAL_SHEET), Kind::Rental)?);

    let (scheduled, overdue) = schedule(Some(revenues), today)?;
    let mut owed_by_project: HashMap<String, Decimal> = HashMap::new();
    for loan in all
        .iter_mut()
        .filter(|loan| loan.kind == Kind::Operation && !loan.repaid)
    {
        let project = loan.name.to_lowercase();
        loan.late |= overdue.contains(&project);
        if !loan.late {
            *owed_by_project.entry(project).or_default() += loan.value_eur;
        }
    }
    // A loan whose capital is back but that LPB has not marked repaid has no instalment left to
    // compare with.
    let disagrees = owed_by_project.iter().any(|(project, owed)| {
        *owed > Decimal::ZERO && scheduled.get(project).is_some_and(|next| next != owed)
    });
    if disagrees {
        return Err(ExportError::Incomplete);
    }
    Ok(Portfolio {
        loans: all,
        instalments: instalments(Some(revenues))?,
    })
}

// ─── Wallet ─────────────────────────────────────────────────────────────────

/// LPB writes Paris wall-clock time without an offset.
fn executed_at(text: &str) -> Parsed<DateTime<FixedOffset>> {
    NaiveDateTime::parse_from_str(text, "%d/%m/%Y %H:%M:%S")
        .ok()
        .and_then(|local| PARIS.from_local_datetime(&local).earliest())
        .map(|at| at.fixed_offset())
        .ok_or(ExportError::FormatChanged)
}

fn wallet_kind(label: &str) -> (&'static str, Option<String>, Option<u32>) {
    for (kind, pattern) in WALLET_KINDS.iter() {
        let Some(found) = pattern.captures(label) else {
            continue;
        };
        let project = found
            .name("project")
            .map(|m| cut(m.as_str().trim(), NAME_MAX_LENGTH))
            .filter(|project| !project.is_empty());
        let number = found.name("number").and_then(|m| m.as_str().parse().ok());
        return (kind, project, number);
    }
    ("OTHER", None, None)
}

/// Every wallet operation, signed, with its kind. The export has no id either: `operation_id`
/// hashes the label, amount and time, numbered when several operations share all three.
pub fn parse_wallet(data: &[u8]) -> Parsed<Vec<WalletOperation>> {
    let workbook = xlsx::read(data).map_err(|_| ExportError::FormatChanged)?;
    let sheet = workbook.only_sheet().ok_or(ExportError::FormatChanged)?;
    let table = Table::read(
        Some(sheet),
        &[WALLET_NATURE, WALLET_AMOUNT, STATUS, WALLET_EXECUTED],
    )?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    table
        .rows
        .iter()
        .map(|row| {
            let label = table.required(row, WALLET_NATURE)?;
            let status = table.required(row, STATUS)?;
            let amount_eur = table.amount(row, WALLET_AMOUNT)?;
            let executed_at = executed_at(&table.text(row, WALLET_EXECUTED)?)?;
            let key = format!("{label}|{amount_eur}|{}", executed_at.to_rfc3339());
            let rank = seen.entry(key.clone()).or_default();
            *rank += 1;
            let (kind, project, instalment_number) = wallet_kind(&label);
            let method = cut(&table.text(row, WALLET_METHOD)?, STATUS_MAX_LENGTH);
            Ok(WalletOperation {
                operation_id: short_hash(&format!("{key}|{rank}")),
                kind,
                label: cut(&label, LABEL_MAX_LENGTH),
                project,
                instalment_number,
                method: Some(method).filter(|m| !m.is_empty()),
                amount_eur,
                // Only "Réussi" (and "Réussie") is done; `status` keeps LPB's word.
                succeeded: status.to_lowercase().starts_with(SUCCEEDED_STATUS),
                status: cut(&status, STATUS_MAX_LENGTH),
                executed_at,
            })
        })
        .collect()
}

/// Money subscribed to projects the portfolio export does not list yet: LPB adds a loan only once
/// the project's collection closes. Per project with no loan, the successful subscriptions less
/// their cancellations; one fully cancelled drops out.
pub fn pending_subscriptions(
    loans: &[Loan],
    operations: &[WalletOperation],
) -> Vec<PendingSubscription> {
    let with_loan: HashSet<String> = loans.iter().map(|loan| project_key(&loan.name)).collect();
    let mut pending: Vec<PendingSubscription> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for op in operations {
        let subscribes = matches!(op.kind, "SUBSCRIPTION" | "SUBSCRIPTION_CANCELLED");
        let Some(project) = op.project.as_ref().filter(|_| op.succeeded && subscribes) else {
            continue;
        };
        let key = project_key(project);
        if key.is_empty() || with_loan.contains(&key) {
            continue;
        }
        let position = *positions.entry(key).or_insert_with(|| {
            pending.push(PendingSubscription {
                project: project.clone(),
                amount_eur: Decimal::new(0, 2),
                subscribed_at: op.executed_at,
                operation_ids: Vec::new(),
            });
            pending.len() - 1
        });
        let entry = &mut pending[position];
        // A subscription is a debit, a cancellation a credit.
        entry.amount_eur -= op.amount_eur;
        entry.subscribed_at = entry.subscribed_at.min(op.executed_at);
        entry.operation_ids.push(op.operation_id.clone());
    }
    pending.retain(|entry| entry.amount_eur > Decimal::ZERO);
    pending
}

/// The wallet balance shown on the dashboard, e.g. "Solde 1 234,56 €".
pub fn parse_wallet_balance(text: &str) -> Parsed<Decimal> {
    let found = BALANCE.captures(text).ok_or(ExportError::FormatChanged)?;
    let balance = amount(&found[1])?;
    if balance < Decimal::ZERO {
        return Err(ExportError::InvalidData);
    }
    Ok(balance)
}

#[cfg(test)]
mod tests {
    use rust_xlsxwriter::Workbook;

    use super::*;

    const NOTE: &str = "Ces informations sont susceptibles d'évoluer.";
    const OPERATION_HEADER: &str = "Date de collecte (JJ/MM/AAAA)|Nom du projet|Statut|\
        Montant investi (€)|Taux annuel total (%)|Date de signature (JJ/MM/AAAA)|\
        Date de remboursement minimale (JJ/MM/AAAA)|Date de remboursement maximale (JJ/MM/AAAA)|\
        Remboursement total brut à ce jour (€)|Dont capital (€)|Dont intérêts (€)";
    const RENTAL_HEADER: &str = "Date de collecte (JJ/MM/AAAA)|Nom du projet|Statut|\
        Montant investi (€)|Rendement cible annuel (%)|Date de fin prévisionnelle (JJ/MM/AAAA)|\
        Dont capital remboursé (€)";
    const SCHEDULE_HEADER: &str = "Type de projet|Projet|Échéance|Statut|Montant à payer (€)|\
        Capital restant dû avant paiement (€)|Part des intérêts / coupon (€)|\
        Part du capital (€)|Part du bonus (€)|Part de la pénalité (€)|Prolongation ?|\
        Date d'échéance (JJ/MM/AAAA)|Date de paiement (JJ/MM/AAAA)";
    const WALLET_HEADER: &str =
        "Nature de la transaction|Moyen de paiement|Détails|Montant|Statut|Date d’exécution";

    /// Rows written `a|b|c`: a cell that reads as a plain number is one, an empty cell is left
    /// out, as LPB does.
    fn workbook(sheets: &[(&str, Vec<String>)]) -> Vec<u8> {
        let mut book = Workbook::new();
        for (name, rows) in sheets {
            let sheet = book.add_worksheet();
            sheet.set_name(*name).expect("sheet name");
            for (r, row) in rows.iter().enumerate() {
                for (c, cell) in row.split('|').enumerate().filter(|(_, c)| !c.is_empty()) {
                    let (r, c) = (r as u32, c as u16);
                    match cell.parse::<Decimal>().ok().and_then(|n| n.to_f64()) {
                        Some(number) => sheet.write_number(r, c, number).expect("a number"),
                        None => sheet.write_string(r, c, cell).expect("a text"),
                    };
                }
            }
        }
        book.save_to_buffer().expect("a workbook")
    }

    fn today() -> NaiveDate {
        day(2026, 6, 15)
    }

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("a date")
    }

    fn eur(text: &str) -> Decimal {
        text.parse().expect("an amount")
    }

    fn loan(name: &str, status: &str, invested: &str, capital: &str) -> String {
        format!(
            "01/02/2025|{name}|{status}|{invested}|10.5|15/02/2025|01/08/2026|01/02/2027||{capital}|12.5"
        )
    }

    fn instalment(project: &str, status: &str, owed: &str, due: &str) -> String {
        format!("Opération|{project}|1|{status}|50|{owed}|50|0|0|0|Non|{due}|")
    }

    fn export(loans: &[String], schedule: &[String], rentals: &[String]) -> Vec<u8> {
        let with = |head: &[&str], rows: &[String]| {
            let head = head.iter().map(|line| (*line).to_owned());
            head.chain(rows.iter().cloned()).collect::<Vec<_>>()
        };
        workbook(&[
            (OPERATION_SHEET, with(&[NOTE, OPERATION_HEADER], loans)),
            (RENTAL_SHEET, with(&[NOTE, RENTAL_HEADER], rentals)),
            (SCHEDULE_SHEET, with(&[SCHEDULE_HEADER], schedule)),
        ])
    }

    fn read(loans: &[String], schedule: &[String]) -> Parsed<Portfolio> {
        parse_portfolio(&export(loans, schedule, &[]), today())
    }

    fn wallet(rows: &[String]) -> Vec<u8> {
        let mut lines = vec![WALLET_HEADER.to_owned()];
        lines.extend_from_slice(rows);
        workbook(&[("Feuil1", lines)])
    }

    fn movement(label: &str, amount: &str) -> String {
        format!("{label}|Transfert||{amount}|Réussi|10/03/2026 09:15:00")
    }

    #[test]
    fn a_running_loan_is_worth_its_capital_still_owed() {
        let read = read(
            &[loan("Projet Alpha", "Finalisée", "1000", "250")],
            &[
                instalment("Projet Alpha", "Payée", "1000", "01/03/2026"),
                instalment("Projet Alpha", "Programmée", "750", "01/07/2026"),
                instalment("Projet Alpha", "Programmée", "500", "01/10/2026"),
            ],
        )
        .expect("a portfolio");
        let [only] = read.loans.as_slice() else {
            panic!("one loan");
        };
        assert_eq!(only.value_eur, eur("750.00"));
        assert_eq!(only.invested_eur, eur("1000.00"));
        assert_eq!(only.collected_on, Some(day(2025, 2, 1)));
        assert_eq!(only.maturity_on, Some(day(2027, 2, 1)));
        assert_eq!(only.rate_percent, Some(eur("10.50")));
        assert_eq!(
            (only.kind, only.repaid, only.late),
            (Kind::Operation, false, false)
        );
        let [paid, scheduled, _] = read.instalments.as_slice() else {
            panic!("three instalments");
        };
        assert_eq!((paid.paid, scheduled.paid), (true, false));
        assert_eq!((paid.number, paid.extended), (Some(1), false));
        assert_eq!(scheduled.due_on, Some(day(2026, 7, 1)));
        assert_eq!(scheduled.capital_owed_before_eur, Some(eur("750.00")));
    }

    /// The ids of `services/premiere-brique-auth` for the same rows, computed there: a member's
    /// instance may move from one reader to the other.
    #[test]
    fn the_ids_are_those_of_the_python_sidecar() {
        let read =
            read(&[loan("Projet Alpha", "Finalisée", "100", "0")], &[]).expect("a portfolio");
        assert_eq!(read.loans[0].loan_id, "4b4b15459b9227762033121f");
        let operations = parse_wallet(&wallet(&[
            movement("CSG/CRDS", "-1,00 €"),
            movement("CSG/CRDS", "-1,00 €"),
        ]))
        .expect("a wallet");
        assert_eq!(operations[0].operation_id, "68acb792ada134b73e7163ec");
        assert_eq!(operations[1].operation_id, "154797c15eb832c3cf865aa0");
    }

    /// Read as the Python sidecar does: a formula by the result stored with it, an error as
    /// something that is no amount, never as an empty cell.
    #[test]
    fn a_formula_is_read_by_its_result_and_an_error_is_refused() {
        let capital = |result: &str| {
            let mut book = Workbook::new();
            for (name, header) in [
                (OPERATION_SHEET, OPERATION_HEADER),
                (RENTAL_SHEET, RENTAL_HEADER),
                (SCHEDULE_SHEET, SCHEDULE_HEADER),
            ] {
                let sheet = book.add_worksheet();
                sheet.set_name(name).expect("sheet name");
                for (c, title) in header.split('|').enumerate() {
                    sheet.write_string(0, c as u16, title).expect("a title");
                }
                if name == RENTAL_SHEET {
                    for (c, text) in ["01/02/2025", "Projet Loyer", "En cours", "1000"]
                        .into_iter()
                        .enumerate()
                    {
                        sheet.write_string(1, c as u16, text).expect("a text");
                    }
                    let formula = rust_xlsxwriter::Formula::new("=A1").set_result(result);
                    sheet.write_formula(1, 6, formula).expect("a formula");
                }
            }
            let data = book.save_to_buffer().expect("a workbook");
            parse_portfolio(&data, today()).map(|read| read.loans[0].value_eur)
        };
        assert_eq!(capital("250"), Ok(eur("750.00")));
        assert_eq!(capital("#REF!"), Err(ExportError::FormatChanged));
        // Written by a program that computes nothing: there is no figure to read.
        let uncomputed = text_of(Some(&Cell::Formula(None)));
        assert_eq!(uncomputed, Err(ExportError::FormatChanged));
    }

    #[test]
    fn a_repaid_loan_is_kept_at_zero() {
        let read =
            read(&[loan("Projet Beta", "Remboursée", "500", "500")], &[]).expect("a portfolio");
        assert!(read.loans[0].repaid);
        assert_eq!(read.loans[0].value_eur, Decimal::ZERO);
    }

    #[test]
    fn a_loan_disagreeing_with_its_schedule_is_incomplete() {
        let error = read(
            &[loan("Projet Alpha", "Finalisée", "1000", "250")],
            &[instalment(
                "Projet Alpha",
                "Programmée",
                "900",
                "01/07/2026",
            )],
        )
        .expect_err("the sheets disagree");
        assert_eq!(error, ExportError::Incomplete);
    }

    #[test]
    fn an_overdue_instalment_or_a_late_status_takes_the_loan_out_of_the_check() {
        let read = read(
            &[
                loan("Projet Gamma", "Finalisée", "1000", "0"),
                loan("Projet Delta", "En retard", "800", "0"),
            ],
            &[instalment(
                "Projet Gamma",
                "Programmée",
                "2400",
                "14/06/2026",
            )],
        )
        .expect("a portfolio");
        assert!(read.loans.iter().all(|loan| loan.late));
        assert_eq!(read.loans[0].value_eur, eur("1000.00"));
    }

    #[test]
    fn an_instalment_due_today_is_not_late() {
        let read = read(
            &[loan("Projet Gamma", "Finalisée", "1000", "0")],
            &[instalment(
                "Projet Gamma",
                "Programmée",
                "1000",
                "15/06/2026",
            )],
        )
        .expect("a portfolio");
        assert!(!read.loans[0].late);
    }

    #[test]
    fn two_subscriptions_to_one_project_on_one_day_are_one_loan() {
        let read = read(
            &[
                loan("Projet Alpha", "Finalisée", "100", "0"),
                loan("Projet Alpha", "Finalisée", "50", "0"),
            ],
            &[instalment(
                "Projet Alpha",
                "Programmée",
                "150",
                "01/07/2026",
            )],
        )
        .expect("a portfolio");
        assert_eq!(read.loans.len(), 1);
        assert_eq!(read.loans[0].value_eur, eur("150.00"));
    }

    #[test]
    fn rental_loans_are_read_from_their_own_sheet() {
        let rental = "01/01/2025|Résidence Epsilon|En cours|300|6|01/01/2030|10".to_owned();
        let read = parse_portfolio(&export(&[], &[], &[rental]), today()).expect("a portfolio");
        assert_eq!(read.loans[0].kind, Kind::Rental);
        assert_eq!(read.loans[0].value_eur, eur("290.00"));
    }

    #[test]
    fn columns_are_found_by_their_header() {
        let reversed = |line: &str| line.split('|').rev().collect::<Vec<_>>().join("|");
        let data = workbook(&[
            (
                OPERATION_SHEET,
                vec![
                    reversed(OPERATION_HEADER),
                    reversed(&loan("Projet Alpha", "Finalisée", "1 000,00 €", "250,50")),
                ],
            ),
            (SCHEDULE_SHEET, vec![SCHEDULE_HEADER.to_owned()]),
        ]);
        let read = parse_portfolio(&data, today()).expect("a portfolio");
        assert_eq!(read.loans[0].value_eur, eur("749.50"));
    }

    #[test]
    fn what_cannot_be_read_is_a_format_change() {
        let header = vec![OPERATION_HEADER.to_owned()];
        let schedule = vec![SCHEDULE_HEADER.to_owned()];
        for data in
            [
                b"<html>not a file</html>".to_vec(),
                // A sheet missing, then rows under an unknown header.
                workbook(&[(OPERATION_SHEET, header)]),
                workbook(&[
                    (
                        OPERATION_SHEET,
                        vec!["Autre|Entête".to_owned(), "x|y".to_owned()],
                    ),
                    (SCHEDULE_SHEET, schedule),
                ]),
                export(
                    &[loan("Projet Alpha", "Finalisée", "beaucoup", "0")],
                    &[],
                    &[],
                ),
                export(&[loan("Projet Alpha", "Finalisée", "1E+30", "0")], &[], &[]),
                export(&[loan("Projet Alpha", "", "10", "0")], &[], &[]),
                export(
                    &[loan("Projet Alpha", "Finalisée", "10", "0")
                        .replace("01/02/2025", "2025-02-01")],
                    &[],
                    &[],
                ),
            ]
        {
            let error = parse_portfolio(&data, today()).expect_err("unreadable");
            assert_eq!(error, ExportError::FormatChanged);
        }
    }

    #[test]
    fn a_negative_amount_is_invalid() {
        let error =
            read(&[loan("Projet Alpha", "Finalisée", "-5", "0")], &[]).expect_err("negative");
        assert_eq!(error, ExportError::InvalidData);
    }

    #[test]
    fn each_wallet_nature_gets_its_kind() {
        let operations = parse_wallet(&wallet(&[
            movement("Souscription au projet Projet Alpha 🎄", "-500,00 €"),
            movement(
                "Annulation de la souscription au projet Projet Alpha 🎄",
                "500,00 €",
            ),
            movement(
                "Remboursement mensualité nº12 liée au projet Projet Beta ",
                "41,25 €",
            ),
            movement("CSG/CRDS", "-1,72 €"),
            movement("Prélèvement IR", "-1,28 €"),
            movement("Crédit du compte", "1 000,00 €"),
            movement("Intérêts du solde rémunéré", "0,12 €"),
            movement("Rémunération code cadeau - Projet Gamma", "5,00 €"),
            movement("Virement mystère", "1,00 €"),
            movement(
                "Remboursement anticipé lié au projet Projet Beta",
                "500,00 €",
            ),
            movement(
                "Remboursement de la souscription au projet Projet Delta",
                "250,00 €",
            ),
            movement("Retrait vers votre compte bancaire", "-100,00 €"),
        ]))
        .expect("a wallet");
        let kinds: Vec<&str> = operations.iter().map(|op| op.kind).collect();
        assert_eq!(
            kinds,
            [
                "SUBSCRIPTION",
                "SUBSCRIPTION_CANCELLED",
                "REPAYMENT",
                "CSG_CRDS",
                "INCOME_TAX",
                "TOP_UP",
                "WALLET_INTEREST",
                "GIFT_CODE",
                "OTHER",
                "REPAYMENT",
                "SUBSCRIPTION_CANCELLED",
                "WITHDRAWAL",
            ]
        );
        assert_eq!(operations[0].project.as_deref(), Some("Projet Alpha 🎄"));
        assert_eq!(operations[2].project.as_deref(), Some("Projet Beta"));
        assert_eq!(operations[2].instalment_number, Some(12));
        assert_eq!(operations[9].project.as_deref(), Some("Projet Beta"));
        assert_eq!(operations[10].project.as_deref(), Some("Projet Delta"));
        assert_eq!(operations[3].amount_eur, eur("-1.72"));
        // Paris wall-clock time, with its offset.
        assert_eq!(
            operations[0].executed_at.to_rfc3339(),
            "2026-03-10T09:15:00+01:00"
        );
    }

    #[test]
    fn an_operation_that_did_not_go_through_is_kept_and_marked() {
        let failed = movement("Crédit du compte", "50,00 €").replace("Réussi", "Échec");
        let operations = parse_wallet(&wallet(&[failed])).expect("a wallet");
        assert!(!operations[0].succeeded);
        assert_eq!(operations[0].status, "Échec");
    }

    #[test]
    fn an_unreadable_wallet_time_is_a_format_change() {
        let row = movement("CSG/CRDS", "-1,00 €").replace("10/03/2026 09:15:00", "hier");
        assert_eq!(
            parse_wallet(&wallet(&[row])).expect_err("unreadable"),
            ExportError::FormatChanged
        );
    }

    #[test]
    fn money_in_a_project_still_collecting_is_pending() {
        let loans = read(&[loan("Le Sapin", "Finalisée", "100", "0")], &[]).expect("a portfolio");
        let failed = movement("Souscription au projet Projet Raté", "-80,00 €");
        let operations = parse_wallet(&wallet(&[
            // A project of the portfolio, whose label carries an emoji and its selector.
            movement(
                "Souscription au projet Le Sapin \u{1F3D7}\u{FE0F}",
                "-100,00 €",
            ),
            movement("Souscription au projet Projet Zêta 🎄", "-200,00 €"),
            movement("Souscription au projet Projet Zêta 🎄", "-50,00 €"),
            movement("Souscription au projet Projet Annulé", "-300,00 €"),
            movement(
                "Annulation de la souscription au projet Projet Annulé",
                "300,00 €",
            ),
            failed.replace("Réussi", "Échec"),
        ]))
        .expect("a wallet");
        let pending = pending_subscriptions(&loans.loans, &operations);
        let [only] = pending.as_slice() else {
            panic!("one pending subscription");
        };
        assert_eq!(only.project, "Projet Zêta 🎄");
        assert_eq!(only.amount_eur, eur("250.00"));
        assert_eq!(only.operation_ids.len(), 2);
    }

    #[test]
    fn the_dashboard_balance_is_read() {
        for (text, expected) in [
            ("Solde 1\u{202f}234,56\u{a0}€", "1234.56"),
            (
                "Voir mon porte-monnaie. Le solde actuel est : Solde 0,00 €",
                "0.00",
            ),
            ("Solde 12 €", "12.00"),
        ] {
            assert_eq!(parse_wallet_balance(text), Ok(eur(expected)));
        }
        for unreadable in ["Solde", "Solde 1 234,567 €", "Solde 1 234,,56 €"] {
            let balance = parse_wallet_balance(unreadable);
            assert_eq!(balance, Err(ExportError::FormatChanged), "{unreadable}");
        }
        assert_eq!(
            parse_wallet_balance("Solde - 5,00 €"),
            Err(ExportError::InvalidData)
        );
    }
}
