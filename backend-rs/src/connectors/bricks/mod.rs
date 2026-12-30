//! Bricks.co: the member signs in with e-mail and password, then the code Bricks e-mails. The
//! `bricks-auth` sidecar keeps the browser state as the session; each sync reads every
//! crowdfunding contract (the lines of one CROWDFUNDING account) and the wallet (one CHECKING
//! account), and stores the refreshed browser state. Fail closed: nothing is written unless the contracts
//! add up to Bricks' own total.

mod curve;
mod finished;
mod sheets;
mod wallet;

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use crate::db::DbHandle;
use async_trait::async_trait;
use axum::Json as AxumJson;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use regex::Regex;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::sidecar::flow::{self, Login};
use super::sidecar::portfolio::{self, PortfolioAccount};
use super::sidecar::template::error;
use super::sidecar::web::consume;
use super::sidecar::{
    AuthInitResponse, JobResult, SessionStatusResponse, SidecarClient, SidecarSession, SyncError,
    SyncJob, SyncStrategy, SyncTemplate,
};
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::http::client_ip::ClientIp;
use crate::http::json::{Errors, Json, Validate};
use crate::http::rate_limit::policies;
use crate::ledger::accounts;
use crate::ledger::crowdfunding_loans::{self, LoanRecord, Provider};
use crate::ledger::members;
use crate::ledger::model::{AccountType, HoldingDraft};
use crate::ledger::providers::{BRICKS as PROVIDER, BRICKS_LINE_PREFIX};
use crate::ledger::sidecar::{SidecarBank, SidecarErrorCode, SourceSyncResult};
use crate::ledger::sync_values::limit;
use crate::routes::Routes;

const BANK: SidecarBank = SidecarBank::Bricks;
const ACCOUNT_COLOR: &str = "#f59e0b";
const CONTRACTS_ID: &str = "bricks_contracts";
const CONTRACTS_NAME: &str = "Bricks";
/// The account per contract earlier imports wrote.
const PER_CONTRACT_PREFIX: &str = "bricks_property_";
const WALLET_ID: &str = "bricks_wallet";
const ROYALTY: &str = "royalty";
const WALLET_NAME: &str = "Bricks wallet";
/// `account_holding.name` is VARCHAR(255); the sidecar caps names at 200.
const MAX_NAME_LENGTH: usize = 255;
const AUTH_RATE_LIMITED: &str =
    "Too many Bricks authentication attempts. Please wait before retrying.";
const SYNC_RATE_LIMITED: &str =
    "Too many Bricks synchronization requests. Please wait before retrying.";
/// Each limit outlasts the sidecar's own: giving up first would lose a session whose e-mailed code
/// is spent, or leave a parked browser nobody can finish. Two page calls of 25 s, then the close.
const COMPLETE_TIMEOUT: Duration = Duration::from_secs(90);
/// Camoufox starts first, then one call per contract.
const PORTFOLIO_TIMEOUT: Duration = Duration::from_secs(150);
const LOGIN: Login = Login {
    timeout: Duration::from_secs(120),
    initiate_message: "Could not initiate Bricks authentication",
    complete_message: "Could not complete Bricks authentication",
    no_session: "Bricks did not return a session",
    complete_failure: Some(SidecarErrorCode::InvalidOtp),
};

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4,10}$").expect("regex"));

pub fn register(routes: &mut Routes) {
    routes
        .post("/api/bricks/auth/initiate", initiate)
        .post("/api/bricks/auth/complete", complete)
        .post("/api/bricks/sync", sync_now)
        .get("/api/bricks/status", status)
        .delete("/api/bricks/session", clear);
}

#[derive(Debug, Deserialize)]
struct InitiateRequest {
    email: Option<String>,
    password: Option<String>,
}

impl Validate for InitiateRequest {
    fn validate(&self, e: &mut Errors) {
        let (email, password) = (self.email.as_deref(), self.password.as_deref());
        e.not_blank("email", email).size("email", email, 3, 254);
        e.not_blank("password", password)
            .size("password", password, 0, 200);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompleteRequest {
    process_id: Option<String>,
    code: Option<String>,
}

impl Validate for CompleteRequest {
    fn validate(&self, e: &mut Errors) {
        let (process_id, code) = (self.process_id.as_deref(), self.code.as_deref());
        e.not_blank("processId", process_id)
            .size("processId", process_id, 0, 100);
        e.not_blank("code", code)
            .pattern_default("code", code, &CODE, r"\d{4,10}");
    }
}

fn client(state: &AppState) -> SidecarClient {
    SidecarClient::new(state, BANK, SidecarErrorCode::AuthAttemptExpired)
}

fn template() -> SyncTemplate<Strategy> {
    SyncTemplate::new(BANK, Strategy, false)
}

async fn initiate(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
    Json(req): Json<InitiateRequest>,
) -> AppResult<AxumJson<AuthInitResponse>> {
    consume(&state, &policies::BRICKS_AUTH, &ip, AUTH_RATE_LIMITED)?;
    let body = json!({ "email": req.email, "password": req.password });
    let response = flow::initiate(
        &state,
        &client(&state),
        &template(),
        &LOGIN,
        &body,
        auth.member_id,
    )
    .await?;
    Ok(AxumJson(response))
}

async fn complete(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
    Json(req): Json<CompleteRequest>,
) -> AppResult<AxumJson<SessionStatusResponse>> {
    // A wrong e-mailed code can be typed again, so codes get a bucket of their own.
    consume(&state, &policies::BRICKS_COMPLETE, &ip, AUTH_RATE_LIMITED)?;
    let body = json!({ "processId": req.process_id, "code": req.code });
    let session = flow::complete(
        &state,
        &client(&state),
        &template(),
        &LOGIN,
        COMPLETE_TIMEOUT,
        &body,
        auth.member_id,
    )
    .await?;
    Ok(AxumJson(SessionStatusResponse::of(&session)))
}

async fn sync_now(State(state): State<AppState>, auth: Auth, ip: ClientIp) -> AppResult<Response> {
    consume(&state, &policies::SYNC, &ip, SYNC_RATE_LIMITED)?;
    let status = queue_sync(&state, auth.member_id).await?;
    Ok((StatusCode::ACCEPTED, AxumJson(status)).into_response())
}

async fn status(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<AxumJson<SessionStatusResponse>> {
    Ok(AxumJson(get_status(&state, auth.member_id).await?))
}

async fn clear(State(state): State<AppState>, auth: Auth) -> AppResult<StatusCode> {
    template().clear(&state, auth.member_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn queue_sync(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    Ok(SessionStatusResponse::of(
        &template().queue(state, member_id, false).await?,
    ))
}

pub async fn get_status(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    Ok(template()
        .find(state, member_id)
        .await?
        .map_or_else(SessionStatusResponse::inactive, |s| {
            SessionStatusResponse::of(&s)
        }))
}

pub async fn recover_interrupted_syncs(state: &AppState) -> sqlx::Result<u64> {
    template().recover_interrupted(state).await
}

/// The daily scheduler's entry.
pub async fn resync_reporting(state: &AppState, member_id: i64) -> SourceSyncResult {
    template().resync_reporting(state, member_id).await
}

// --- the sidecar's portfolio ---------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawContract {
    property_id: Option<String>,
    name: Option<String>,
    refunded: Option<bool>,
    value_eur: Option<Decimal>,
    details: Option<RawDetails>,
}

/// What the sidecar reads beyond the value; absent from an older image.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDetails {
    contract_type: Option<String>,
    status: Option<String>,
    invested_at: Option<DateTime<FixedOffset>>,
    interest_rate: Option<Decimal>,
    cost_eur: Option<Decimal>,
    capital_returned: Option<Vec<RawAmount>>,
    revenues: Option<Vec<RawAmount>>,
    prices: Option<Vec<RawPrice>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPrice {
    /// `YYYY-MM`.
    month: String,
    value_eur: Decimal,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAmount {
    at: DateTime<FixedOffset>,
    value_eur: Decimal,
}

impl RawDetails {
    /// The brick's price by month, oldest first; none when a month cannot be read.
    fn prices(&self) -> Vec<(NaiveDate, Decimal)> {
        let month = |p: &RawPrice| Some((format!("{}-01", p.month).parse().ok()?, p.value_eur));
        let read: Option<Vec<_>> = self.prices.iter().flatten().map(month).collect();
        let mut prices = read.unwrap_or_default();
        prices.sort_by_key(|(month, _)| *month);
        prices
    }

    /// What the bricks still held cost: what was paid less the capital that came back. Only for a
    /// royalty contract, whose bricks Bricks revalues. A bond is worth the capital still lent, and
    /// that is its cost: what it repaid is not among these figures, and would read as a loss.
    fn cost(&self) -> Option<Decimal> {
        if self.contract_type.as_deref() != Some(ROYALTY) {
            return None;
        }
        let returned: Decimal = self
            .capital_returned
            .as_ref()?
            .iter()
            .map(|amount| amount.value_eur)
            .sum();
        Some((self.cost_eur? - returned).max(Decimal::ZERO))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPortfolio {
    currency: Option<String>,
    contracts: Option<Vec<RawContract>>,
    contracts_total_eur: Option<Decimal>,
    wallet_eur: Option<Decimal>,
    wallet_operations: Option<Vec<wallet::Operation>>,
    wallet_reconciled: Option<bool>,
    #[serde(default)]
    snapshot_complete: bool,
    session_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Contract {
    property_id: String,
    name: String,
    refunded: bool,
    value_eur: Decimal,
    /// What the bricks held cost; their value when Bricks does not say enough.
    cost_eur: Decimal,
    contract_type: Option<String>,
    sheet: Option<sheets::Sheet>,
    prices: Vec<(NaiveDate, Decimal)>,
}

pub struct Prepared {
    contracts: Vec<Contract>,
    wallet_eur: Decimal,
    wallet_operations: Option<Vec<wallet::Operation>>,
    wallet_reconciled: bool,
    session_state: String,
}

fn amount(value: Option<Decimal>) -> Result<Decimal, SyncError> {
    match value {
        Some(v) if !v.is_sign_negative() && v.scale() <= 2 => Ok(v),
        _ => Err(error(
            SidecarErrorCode::InvalidData,
            "Bricks returned an invalid amount",
        )),
    }
}

/// The sidecar's own rule (`portfolio_parser._property_id`): a stricter one here would stop every
/// contract's sync over one id the sidecar passed.
fn accepted_property_id(id: String) -> Option<String> {
    let id = id.trim();
    (!id.is_empty() && id.chars().count() <= 100 && id != "." && id != "..").then(|| id.to_owned())
}

/// The sidecar already reconciles to the cent; the same checks here keep a sidecar bug or an
/// older image from writing a partial portfolio.
fn prepare(raw: RawPortfolio) -> Result<Prepared, SyncError> {
    let format_changed =
        |message: &str| error(SidecarErrorCode::UpstreamFormatChanged, message.to_owned());
    if raw.currency.as_deref() != Some("EUR") {
        return Err(format_changed("Bricks reported a currency other than EUR"));
    }
    if !raw.snapshot_complete {
        return Err(error(
            SidecarErrorCode::PortfolioIncomplete,
            "Bricks returned an incomplete portfolio",
        ));
    }
    let session_state = raw
        .session_state
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            error(
                SidecarErrorCode::InvalidData,
                "Bricks did not return a session",
            )
        })?;
    let raw_contracts = raw
        .contracts
        .ok_or_else(|| format_changed("Bricks returned no contract list"))?;
    let mut seen = HashSet::new();
    let mut contracts = Vec::with_capacity(raw_contracts.len());
    for raw in raw_contracts {
        let property_id = raw
            .property_id
            .and_then(accepted_property_id)
            .ok_or_else(|| format_changed("Bricks returned an unexpected contract id"))?;
        if !seen.insert(property_id.clone()) {
            return Err(format_changed("Bricks returned the same contract twice"));
        }
        let refunded = raw
            .refunded
            .ok_or_else(|| format_changed("Bricks returned a contract without its status"))?;
        let value_eur = amount(raw.value_eur)?;
        if refunded && !value_eur.is_zero() {
            return Err(error(
                SidecarErrorCode::InvalidData,
                "Bricks valued a refunded contract",
            ));
        }
        contracts.push(Contract {
            property_id,
            name: limit(raw.name.as_deref(), MAX_NAME_LENGTH, "Bricks"),
            refunded,
            value_eur,
            cost_eur: raw
                .details
                .as_ref()
                .and_then(RawDetails::cost)
                .unwrap_or(value_eur),
            sheet: raw.details.as_ref().and_then(sheets::Sheet::read),
            prices: raw
                .details
                .as_ref()
                .map(RawDetails::prices)
                .unwrap_or_default(),
            contract_type: raw.details.and_then(|d| d.contract_type),
        });
    }
    let total = amount(raw.contracts_total_eur)?;
    if contracts.iter().map(|c| c.value_eur).sum::<Decimal>() != total {
        return Err(error(
            SidecarErrorCode::PortfolioIncomplete,
            "Bricks contracts do not add up to the portfolio total",
        ));
    }
    Ok(Prepared {
        contracts,
        wallet_eur: amount(raw.wallet_eur)?,
        wallet_reconciled: raw.wallet_reconciled == Some(true),
        wallet_operations: raw.wallet_operations,
        session_state,
    })
}

/// `BRICKS-<hash of the property id>`: a contract keeps its line whatever Bricks calls it.
pub fn line_ticker(property_id: &str) -> String {
    let digest = hex::encode(Sha256::digest(property_id.as_bytes()));
    format!("{BRICKS_LINE_PREFIX}{}", digest[..16].to_uppercase())
}

/// A contract's line, whose gain is what Bricks revalued it by. What it paid is in the wallet's
/// transactions.
fn line(contract: &Contract, synced_at: DateTime<Utc>) -> HoldingDraft {
    HoldingDraft {
        ticker: line_ticker(&contract.property_id),
        name: Some(contract.name.clone()),
        quantity: Decimal::ONE,
        average_buy_in: Some(contract.cost_eur),
        current_price: Some(contract.value_eur),
        quote_currency: Some("EUR".to_owned()),
        provider_value_eur: Some(contract.value_eur),
        provider_price_date: None,
        provider_pnl_eur: Some(contract.value_eur - contract.cost_eur),
        last_synced_at: Some(synced_at),
        provider_wealth_tier: None,
        isin: None,
    }
}

/// A crowdfunding account of Bricks', worth what was invested in it.
fn crowdfunding<'a>(external_id: &'a str, name: &'a str, value: Decimal) -> PortfolioAccount<'a> {
    PortfolioAccount {
        external_id,
        name,
        account_type: AccountType::Crowdfunding,
        provider: PROVIDER,
        color: ACCOUNT_COLOR,
        balance_eur: value,
        cash_balance: None,
        invested_eur: value,
    }
}

/// The contracts as the lines of one account. The snapshot is complete and reconciled, so a
/// contract it values at 0 or no longer lists (refunded, resold) is no longer held and has no line.
async fn write_contracts(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    member_id: i64,
    prepared: &Prepared,
    synced_at: DateTime<Utc>,
) -> JobResult<()> {
    // An account per contract goes to 0, its contract now being a line. One the member made manual
    // is theirs: it stays, and its contract gets no line, or it would count twice.
    let mut kept = HashSet::new();
    let mut per_contract = false;
    for old in accounts::find_all_by_member_and_external_id_prefix_for_update(
        &mut *conn,
        member_id,
        PER_CONTRACT_PREFIX,
    )
    .await?
    {
        let Some(external_id) = old.external_account_id.as_deref() else {
            continue;
        };
        per_contract = true;
        if old.is_manual {
            kept.extend(
                external_id
                    .strip_prefix(PER_CONTRACT_PREFIX)
                    .map(str::to_owned),
            );
            continue;
        }
        let emptied = crowdfunding(external_id, &old.name, Decimal::ZERO);
        portfolio::write(state, conn, member_id, &emptied, &[], synced_at).await?;
    }
    let held: Vec<&Contract> = prepared
        .contracts
        .iter()
        .filter(|c| !c.refunded && !kept.contains(&c.property_id))
        .collect();
    // One Bricks values at 0 has no line, but its sheet still says that it is late or in default.
    let lines: Vec<HoldingDraft> = held
        .iter()
        .filter(|c| !c.value_eur.is_zero())
        .map(|c| line(c, synced_at))
        .collect();
    // Locked until the import ends: a member who makes it manual meanwhile waits for it, or the
    // import sees the change and leaves it alone.
    let existing = accounts::find_all_by_member_and_external_id_prefix_for_update(
        &mut *conn,
        member_id,
        CONTRACTS_ID,
    )
    .await?
    .into_iter()
    .find(|a| a.external_account_id.as_deref() == Some(CONTRACTS_ID));
    if existing.as_ref().is_some_and(|a| a.is_manual) {
        tracing::warn!(
            "Bricks left the contracts account alone: the member made it manual \
             (member={member_id})"
        );
        return Ok(());
    }
    let operations = prepared
        .wallet_operations
        .as_deref()
        .filter(|_| prepared.wallet_reconciled);
    let stored = match &existing {
        Some(account) => crowdfunding_loans::find_by_account(&mut *conn, account.id).await?,
        None => Vec::new(),
    };
    let finished = operations.map_or_else(Vec::new, |operations| {
        finished::records(&prepared.contracts, &kept, operations, &stored)
    });
    // With no contract held nor finished, an account is emptied but never created.
    let unsaid = finished.is_empty() && held.iter().all(|c| c.sheet.is_none());
    if lines.is_empty() && unsaid && existing.is_none() {
        return Ok(());
    }
    let value: Decimal = lines.iter().filter_map(|l| l.provider_value_eur).sum();
    let cost: Decimal = held.iter().map(|c| c.cost_eur).sum();
    let account = PortfolioAccount {
        invested_eur: cost,
        ..crowdfunding(CONTRACTS_ID, CONTRACTS_NAME, value)
    };
    let Some(account) =
        portfolio::write(state, conn, member_id, &account, &lines, synced_at).await?
    else {
        return Ok(());
    };
    for sheet in &stored {
        let gone = match held.iter().find(|c| c.property_id == sheet.project_key) {
            // Closed, then bought again: that sheet is not about what is held now.
            Some(contract) => sheet.repaid && contract.sheet.is_none(),
            None => {
                // The member's now, in an account of their own.
                kept.contains(&sheet.project_key)
                    || !sheet.repaid
                        && operations.is_some_and(|o| finished::called_off(&sheet.project_key, o))
            }
        };
        if gone {
            crowdfunding_loans::delete(conn, sheet.id).await?;
        }
    }
    let mut records: Vec<LoanRecord> = held
        .iter()
        .filter_map(|c| sheets::record(c, operations))
        .collect();
    records.extend(finished);
    // An account per contract still holds its own past: drawn here too, those days would count twice.
    if let Some(operations) = operations.filter(|_| !per_contract) {
        let now = state.clock.now();
        curve::draw(conn, account.id, &held, operations, now).await?;
    }
    crowdfunding_loans::write(conn, account.id, Provider::Bricks, &records, synced_at).await?;
    Ok(())
}

pub struct Strategy;

#[async_trait]
impl SyncStrategy for Strategy {
    type Prepared = Prepared;

    async fn fetch(&self, state: &AppState, job: &SyncJob) -> JobResult<Prepared> {
        let raw: RawPortfolio = client(state)
            .post(
                "/portfolio",
                &json!({ "sessionState": job.plain_state }),
                PORTFOLIO_TIMEOUT,
                "Could not fetch the Bricks portfolio",
                Some(SidecarErrorCode::SessionExpired),
            )
            .await?;
        Ok(prepare(raw)?)
    }

    async fn commit(
        &self,
        state: &AppState,
        conn: &mut DbHandle<'_>,
        session: &mut SidecarSession,
        job: &SyncJob,
        prepared: &Prepared,
        synced_at: DateTime<Utc>,
    ) -> JobResult<()> {
        if members::find_by_id(&mut *conn, job.member_id)
            .await?
            .is_none()
        {
            return Err(AppError::NotFound("Family member not found".to_owned()).into());
        }
        write_contracts(state, conn, job.member_id, prepared, synced_at).await?;
        let wallet = PortfolioAccount {
            external_id: WALLET_ID,
            name: WALLET_NAME,
            account_type: AccountType::Checking,
            provider: PROVIDER,
            color: ACCOUNT_COLOR,
            balance_eur: prepared.wallet_eur,
            cash_balance: None,
            invested_eur: prepared.wallet_eur,
        };
        portfolio::write(state, conn, job.member_id, &wallet, &[], synced_at).await?;
        wallet::import(
            state,
            conn,
            job.member_id,
            prepared.wallet_operations.as_deref(),
            prepared.wallet_reconciled,
            prepared.wallet_eur,
        )
        .await?;
        // Bricks may rotate its session cookie on every visit; the template saves the row.
        session.update_session_state(state.crypto.encrypt(&prepared.session_state)?, synced_at);
        Ok(())
    }

    fn describe(&self, prepared: &Prepared) -> String {
        format!("contracts={}", prepared.contracts.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(contracts: serde_json::Value, total: &str) -> RawPortfolio {
        serde_json::from_value(json!({
            "currency": "EUR",
            "contracts": contracts,
            "contractsTotalEur": total,
            "walletEur": "20.05",
            "snapshotComplete": true,
            "sessionState": "{\"cookies\":[]}",
        }))
        .unwrap()
    }

    fn contract(id: &str, refunded: bool, value: &str) -> serde_json::Value {
        json!({ "propertyId": id, "name": "Résidence A", "refunded": refunded, "valueEur": value })
    }

    fn code(result: Result<Prepared, SyncError>) -> String {
        result.err().expect("refused").code.expect("coded")
    }

    #[test]
    fn contracts_and_the_wallet_are_read() {
        let prepared = prepare(raw(
            json!([
                contract("p-1", false, "450.00"),
                contract("p-2", true, "0.00")
            ]),
            "450.00",
        ))
        .unwrap();
        assert_eq!(
            prepared.contracts[0],
            Contract {
                property_id: "p-1".to_owned(),
                name: "Résidence A".to_owned(),
                refunded: false,
                value_eur: Decimal::new(45_000, 2),
                cost_eur: Decimal::new(45_000, 2),
                contract_type: None,
                sheet: None,
                prices: Vec::new(),
            }
        );
        assert!(prepared.contracts[1].refunded);
        assert_eq!(prepared.wallet_eur, Decimal::new(2_005, 2));
        assert_eq!(prepared.session_state, "{\"cookies\":[]}");
    }

    #[test]
    fn contracts_that_miss_the_total_by_a_cent_are_refused() {
        let result = prepare(raw(json!([contract("p-1", false, "450.00")]), "450.01"));
        assert_eq!(code(result), SidecarErrorCode::PortfolioIncomplete.as_str());
    }

    #[test]
    fn an_incomplete_snapshot_is_refused() {
        let mut portfolio = raw(json!([]), "0");
        portfolio.snapshot_complete = false;
        assert_eq!(
            code(prepare(portfolio)),
            SidecarErrorCode::PortfolioIncomplete.as_str()
        );
    }

    #[test]
    fn malformed_contracts_are_refused() {
        let cases = [
            (
                json!([contract("..", false, "1.00")]),
                "1.00",
                SidecarErrorCode::UpstreamFormatChanged,
            ),
            (
                json!([
                    contract("p-1", false, "1.00"),
                    contract("p-1", false, "0.00")
                ]),
                "1.00",
                SidecarErrorCode::UpstreamFormatChanged,
            ),
            (
                json!([contract("p-1", false, "-1.00")]),
                "-1.00",
                SidecarErrorCode::InvalidData,
            ),
            (
                json!([contract("p-1", false, "1.001")]),
                "1.001",
                SidecarErrorCode::InvalidData,
            ),
            (
                json!([contract("p-1", true, "1.00")]),
                "1.00",
                SidecarErrorCode::InvalidData,
            ),
        ];
        for (contracts, total, expected) in cases {
            assert_eq!(code(prepare(raw(contracts, total))), expected.as_str());
        }
    }

    #[test]
    fn another_currency_or_a_missing_session_is_refused() {
        let mut portfolio = raw(json!([]), "0");
        portfolio.currency = Some("USD".to_owned());
        assert_eq!(
            code(prepare(portfolio)),
            SidecarErrorCode::UpstreamFormatChanged.as_str()
        );
        let mut portfolio = raw(json!([]), "0");
        portfolio.session_state = Some(" ".to_owned());
        assert_eq!(
            code(prepare(portfolio)),
            SidecarErrorCode::InvalidData.as_str()
        );
    }

    #[test]
    fn a_property_id_up_to_the_sidecars_cap_is_accepted() {
        let longest = "a".repeat(100);
        let prepared = prepare(raw(json!([contract(&longest, false, "0")]), "0")).unwrap();
        assert_eq!(prepared.contracts[0].property_id, longest);
        // Python's `len` counts code points, not bytes.
        let accented = "é".repeat(100);
        assert!(prepare(raw(json!([contract(&accented, false, "0")]), "0")).is_ok());
        for too_long in ["a".repeat(101), "é".repeat(101)] {
            assert_eq!(
                code(prepare(raw(json!([contract(&too_long, false, "0")]), "0"))),
                SidecarErrorCode::UpstreamFormatChanged.as_str()
            );
        }
    }

    #[test]
    fn any_property_id_the_sidecar_passes_is_accepted() {
        let prepared = prepare(raw(
            json!([contract("p_1", false, "0"), contract("p/1 é", false, "0")]),
            "0",
        ))
        .unwrap();
        assert_eq!(prepared.contracts[0].property_id, "p_1");
        assert_eq!(prepared.contracts[1].property_id, "p/1 é");
        for refused in [".", " .. ", " "] {
            assert_eq!(
                code(prepare(raw(json!([contract(refused, false, "0")]), "0"))),
                SidecarErrorCode::UpstreamFormatChanged.as_str()
            );
        }
    }

    #[test]
    fn a_long_name_is_capped_to_the_column() {
        let mut long = contract("p-1", false, "0");
        long["name"] = json!("x".repeat(300));
        let prepared = prepare(raw(json!([long]), "0")).unwrap();
        assert_eq!(prepared.contracts[0].name.len(), MAX_NAME_LENGTH);
    }

    #[test]
    fn a_line_gains_what_bricks_revalued_it_by_and_is_named_by_the_property_id_alone() {
        let contract = |name: &str| Contract {
            property_id: "p-1".to_owned(),
            name: name.to_owned(),
            refunded: false,
            value_eur: Decimal::new(45_000, 2),
            cost_eur: Decimal::new(40_000, 2),
            contract_type: None,
            sheet: None,
            prices: Vec::new(),
        };
        let now = DateTime::<Utc>::UNIX_EPOCH;
        let first = line(&contract("Projet Alpha"), now);
        assert_eq!(first.ticker, line(&contract("Projet Bêta"), now).ticker);
        assert_ne!(first.ticker, line_ticker("p-2"));
        assert!(crate::ledger::providers::is_fund_code(&first.ticker));
        assert_eq!(first.average_buy_in, Some(Decimal::new(40_000, 2)));
        assert_eq!(first.provider_pnl_eur, Some(Decimal::new(5_000, 2)));
    }

    #[test]
    fn only_a_royalty_contract_known_in_full_has_a_cost_of_its_own() {
        let cost = |details: serde_json::Value| {
            let mut raw_contract = contract("p-1", false, "450.00");
            raw_contract["details"] = details;
            prepare(raw(json!([raw_contract]), "450.00"))
                .unwrap()
                .contracts[0]
                .cost_eur
        };
        let details = |kind: &str, returned: serde_json::Value| json!({ "contractType": kind, "costEur": "500.00", "capitalReturned": returned });
        let returned = json!([{ "at": "2018-01-01T10:00:00+00:00", "valueEur": "100.00" }]);
        assert_eq!(cost(details("royalty", json!([]))), Decimal::from(500));
        assert_eq!(cost(details("royalty", returned)), Decimal::from(400));
        let more = json!([{ "at": "2018-01-01T10:00:00+00:00", "valueEur": "600.00" }]);
        assert_eq!(cost(details("royalty", more)), Decimal::ZERO, "all back");
        // Unknown: the cost is the value, so no gain nor loss is made up.
        for unknown in [
            details("obligation", json!([])),
            details("royalty", json!(null)),
            json!({ "contractType": "royalty", "costEur": null, "capitalReturned": [] }),
            json!(null),
        ] {
            assert_eq!(cost(unknown), Decimal::from(450));
        }
    }
}
