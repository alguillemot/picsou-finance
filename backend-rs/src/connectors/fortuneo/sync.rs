//! FortuneoSyncService and FortuneoAdapter: the sidecar calls, the strict validation of a snapshot
//! (all or nothing), and its write: holdings, the ledger (reconciled by id when every row has one,
//! else the trailing window), the day's snapshot and the history reconstructed before it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::db::DbHandle;
use async_trait::async_trait;
use chrono::{DateTime, Days, Months, NaiveDate, TimeDelta, Utc};
use regex::Regex;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;

use super::cash::{self, CashMovement};
use super::writer::{self, Recognition, Upsert};
use crate::AppState;
use crate::connectors::sidecar::flow::{self, Login};
use crate::connectors::sidecar::pending::{Pending, PendingLogins};
use crate::connectors::sidecar::portfolio::{self, PortfolioAccount};
use crate::connectors::sidecar::remembered::{self, Attempt, Credentials, Remembered};
use crate::connectors::sidecar::removals::SignIn;
use crate::connectors::sidecar::template::error;
use crate::connectors::sidecar::{
    AuthInitResponse, JobResult, SessionStatusResponse, SidecarClient, SidecarInitiate,
    SidecarSession, SyncError, SyncJob, SyncStrategy, SyncTemplate,
};
use crate::error::{AppError, AppResult};
use crate::ledger::cash_history::CashByDay;
use crate::ledger::model::{
    Account, AccountType, HoldingDraft, NewTransaction, Transaction as StoredTransaction,
    TransactionType,
};
use crate::ledger::providers::FORTUNEO as PROVIDER;
use crate::ledger::sidecar::{SidecarBank, SidecarErrorCode, SourceSyncResult};
use crate::ledger::sync_values::{
    clean, java_trim, limit, money_close, sum_complete, weighted_average,
};
use crate::ledger::transactions::StoredByContent;
use crate::ledger::valuation::{self, SnapshotContext};
use crate::ledger::{holdings, members, reconstruct, snapshots, transactions};

const BANK: SidecarBank = SidecarBank::Fortuneo;
const PORTFOLIO_TIMEOUT: Duration = Duration::from_secs(120);
/// Longer than the sidecar takes at worst: 30 s to send the code and see it accepted, then 40 s to
/// save the session and close the browser. The code only works once.
const CODE_TIMEOUT: Duration = Duration::from_secs(90);
/// How long a login waits for its code: as long as the sidecar keeps the login.
const PENDING_TTL: TimeDelta = TimeDelta::seconds(600);
const TRANSACTION_WINDOW_DAYS: u64 = 90;
const MAX_TICKER_LENGTH: usize = 30;
const LOGIN: Login = Login {
    // Longer than the sidecar takes at worst: 40 s to reach the form, 10 s to fill it, 15 s to submit
    // it, 15 s for the outcome, 25 s for the session to settle, 15 s to close the browser. Giving up
    // first would leave unsaid whether the password was sent, or accepted.
    timeout: Duration::from_secs(130),
    initiate_message: "Could not initiate Fortuneo authentication",
    complete_message: "Could not complete Fortuneo authentication",
    no_session: "Fortuneo did not return a session",
    complete_failure: Some(SidecarErrorCode::InvalidOtp),
};

static ISIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Z]{2}[A-Z0-9]{10}$").expect("regex"));
static CURRENCY: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Z]{3}$").expect("regex"));

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    isin: Option<String>,
    symbol: Option<String>,
    label: Option<String>,
    quantity: Option<Decimal>,
    buying_price_eur: Option<Decimal>,
    current_price: Option<Decimal>,
    quote_currency: Option<String>,
    current_value_eur: Option<Decimal>,
    pnl_eur: Option<Decimal>,
}

/// One cash-ledger entry; externalId is None when this response shape carries none.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transaction {
    date: Option<NaiveDate>,
    label: Option<String>,
    amount: Option<Decimal>,
    category: Option<String>,
    external_id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    tx_type: Option<String>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    fees: Option<Decimal>,
    isin: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountData {
    external_id: Option<String>,
    name: Option<String>,
    #[serde(rename = "type")]
    account_type: Option<AccountType>,
    balance_eur: Option<Decimal>,
    cash_balance: Option<Decimal>,
    positions: Option<Vec<Option<Position>>>,
    transactions: Option<Vec<Option<Transaction>>>,
    /// None when the sidecar did not read the cash page, which never fails the import.
    cash_movements: Option<Vec<CashMovement>>,
    #[serde(default)]
    snapshot_complete: bool,
}

pub struct PreparedAccount {
    external_id: String,
    name: String,
    account_type: AccountType,
    balance_eur: Decimal,
    /// None for a life insurance or a PER: Fortuneo gives them no cash leg.
    cash_balance: Option<Decimal>,
    /// None when the account has no cost basis of its own (a balance with no funds).
    invested_amount_eur: Option<Decimal>,
    /// None when holdings were not observed (PER, or life-insurance fallback): keeps stored lines.
    positions: Option<Vec<PreparedPosition>>,
    transactions: Vec<PreparedTransaction>,
    cash_movements: Option<Vec<CashMovement>>,
}

#[derive(Debug, Clone)]
struct PreparedPosition {
    ticker: String,
    isin: Option<String>,
    name: String,
    quantity: Decimal,
    average_buy_in_eur: Option<Decimal>,
    current_price: Option<Decimal>,
    quote_currency: Option<String>,
    current_value_eur: Decimal,
    pnl_eur: Option<Decimal>,
}

/// A validated ledger entry, its instrument already resolved to the ticker its holding uses.
#[derive(Debug, Clone)]
struct PreparedTransaction {
    date: NaiveDate,
    label: Option<String>,
    amount: Decimal,
    category: Option<String>,
    external_id: Option<String>,
    kind: Option<String>,
    tx_type: Option<TransactionType>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    fees: Option<Decimal>,
    isin: Option<String>,
    ticker: Option<String>,
}

fn client(state: &AppState) -> SidecarClient {
    SidecarClient::new(state, BANK, SidecarErrorCode::AuthAttemptExpired)
}

fn template() -> SyncTemplate<Strategy> {
    // Lock the member row during commit so post-commit history reconstruction serializes
    // cleanly with concurrent Fortuneo imports for the same member.
    SyncTemplate::new(BANK, Strategy, true)
}

pub struct Strategy;

#[async_trait]
impl SyncStrategy for Strategy {
    type Prepared = Vec<PreparedAccount>;

    async fn fetch(&self, state: &AppState, job: &SyncJob) -> JobResult<Vec<PreparedAccount>> {
        let fetched: Vec<Option<AccountData>> = job
            .read_snapshot(state, || async {
                client(state)
                    .post_for_list(
                        "/accounts",
                        &json!({ "sessionState": job.plain_state }),
                        PORTFOLIO_TIMEOUT,
                        "Could not fetch Fortuneo portfolio",
                        SidecarErrorCode::PortfolioIncomplete,
                        "Fortuneo returned no complete portfolio accounts",
                    )
                    .await
            })
            .await?;
        let prepared = prepare_accounts(state, fetched).await?;
        backfill_prices(state, &prepared, job.member_id).await;
        Ok(prepared)
    }

    async fn commit(
        &self,
        state: &AppState,
        conn: &mut DbHandle<'_>,
        _session: &mut SidecarSession,
        job: &SyncJob,
        prepared: &Vec<PreparedAccount>,
        synced_at: DateTime<Utc>,
    ) -> JobResult<()> {
        if members::find_by_id(&mut *conn, job.member_id)
            .await?
            .is_none()
        {
            return Err(AppError::NotFound("Family member not found".to_owned()).into());
        }
        for data in prepared {
            upsert_account(state, conn, data, job.member_id, synced_at).await?;
        }
        Ok(())
    }

    async fn after_commit(&self, state: &AppState, job: &SyncJob, prepared: &Vec<PreparedAccount>) {
        // Only reconstruct accounts whose synced ledger is complete: when Fortuneo omits stable
        // transaction ids, `sync_transactions` falls back to a 90-day rolling window, and a
        // truncated ledger must never be back-propagated into balance curves. Scope the sweep to
        // Fortuneo's own synced accounts so other sources' accounts on the same member (such as
        // 90-day Enable Banking feeds) are never touched.
        // An empty transaction list passes `all()` vacuously; Fortuneo returning no rows leaves
        // the stored ledger unchanged, so such an account must not be reconstructed.
        let complete_external_ids: Vec<String> = prepared
            .iter()
            .filter(|data| {
                !data.transactions.is_empty()
                    && data.transactions.iter().all(|tx| tx.external_id.is_some())
            })
            .map(|data| data.external_id.clone())
            .collect();
        if complete_external_ids.is_empty() {
            return;
        }
        let accounts: Vec<(i64, String)> = match crate::db::query_as(
            "SELECT id, external_account_id FROM account \
             WHERE member_id = $1 AND deleted_at IS NULL AND is_manual = false \
               AND requisition_id IS NULL AND external_account_id = ANY($2) \
             ORDER BY id",
        )
        .bind(job.member_id)
        .bind(&complete_external_ids)
        .fetch_all(&state.db)
        .await
        {
            Ok(accounts) => accounts,
            Err(e) => {
                tracing::warn!(
                    "Fortuneo history reconstruction could not resolve synced accounts (member={}): {e}",
                    job.member_id
                );
                return;
            }
        };
        // The cash of each past day, for the accounts that have a cash page.
        let mut cash: HashMap<i64, Option<CashByDay>> = HashMap::new();
        for (id, external_id) in &accounts {
            if let Some(data) = prepared
                .iter()
                .find(|data| data.external_id == *external_id && data.account_type.is_investment())
            {
                let read = data.cash_movements.as_deref();
                cash.insert(
                    *id,
                    data.cash_balance.zip(read).map(|(c, m)| cash::by_day(c, m)),
                );
            }
        }
        let account_ids: Vec<i64> = accounts.iter().map(|(id, _)| *id).collect();
        if let Err(e) =
            reconstruct::reconstruct_accounts_with_cash(state, job.member_id, &account_ids, &cash)
                .await
        {
            tracing::warn!(
                "Fortuneo history reconstruction failed (member={}): {e}",
                job.member_id
            );
        }
    }

    fn describe(&self, prepared: &Vec<PreparedAccount>) -> String {
        format!("accounts={}", prepared.len())
    }
}

/// Logins waiting for their code, with any credentials to remember, and the members whose sign-in
/// is under way. Scoped to the running application instance.
#[derive(Default)]
struct Logins {
    pending: PendingLogins,
    signing_in: Mutex<HashSet<i64>>,
}

fn logins(state: &AppState) -> Arc<Logins> {
    state.connectors.jobs.local::<Logins>("fortuneo-logins")
}

/// The one sign-in a member can have under way, until it is dropped: Fortuneo sends a code for each.
struct Turn {
    logins: Arc<Logins>,
    member_id: i64,
}

impl Logins {
    fn signing_in(&self) -> MutexGuard<'_, HashSet<i64>> {
        self.signing_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Turn {
    fn take(state: &AppState, member_id: i64) -> Option<Self> {
        let logins = logins(state);
        let free = logins.signing_in().insert(member_id);
        // Built only when free: dropping one frees the turn, whoever holds it.
        free.then(|| Self { logins, member_id })
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.logins.signing_in().remove(&self.member_id);
    }
}

/// The scheduled sweep of logins abandoned before their code.
pub fn evict_expired_pending_logins(state: &AppState) -> usize {
    logins(state).pending.evict_expired(state.clock.now())
}

/// `credentials` with an empty login use the remembered one.
pub async fn initiate_auth(
    state: &AppState,
    mut credentials: Credentials,
    remember: bool,
    member_id: i64,
) -> AppResult<AuthInitResponse> {
    in_turn(state, member_id, move |state| async move {
        let sign_in = template().sign_in(&state, member_id);
        credentials.login = if credentials.login.is_empty() {
            remembered::login(&state, BANK, member_id).await?
        } else {
            credentials.login.trim().to_owned()
        };
        let attempt = remembered::begin_typed(&state, BANK, member_id, &credentials).await?;
        let answer = ask(&state, &credentials, attempt.as_ref(), member_id).await?;
        let kept = remember.then_some(&credentials);
        open(&state, answer, sign_in, kept, member_id).await
    })
    .await
}

/// Signs in with the remembered credentials.
pub async fn reconnect(state: &AppState, member_id: i64) -> AppResult<AuthInitResponse> {
    in_turn(state, member_id, move |state| async move {
        let sign_in = template().sign_in(&state, member_id);
        let attempt = remembered::begin_attempt(&state, BANK, member_id).await?;
        let credentials = &attempt.credentials;
        let answer = ask(&state, credentials, Some(&attempt), member_id).await?;
        open(&state, answer, sign_in, Some(credentials), member_id).await
    })
    .await
}

/// Runs the member's only sign-in: a second one meanwhile is refused, and sends nothing.
async fn in_turn<F>(
    state: &AppState,
    member_id: i64,
    sign_in: impl FnOnce(AppState) -> F,
) -> AppResult<AuthInitResponse>
where
    F: Future<Output = AppResult<AuthInitResponse>> + Send + 'static,
{
    let turn = Turn::take(state, member_id).ok_or_else(|| {
        SyncError::with_code(
            "RECONNECT_IN_PROGRESS",
            "A sign-in to Fortuneo is already under way.",
        )
    })?;
    let sign_in = sign_in(state.clone());
    // In its own task: a closed browser tab must neither free the turn while Fortuneo still holds
    // the password, nor lose what the attempt says about it.
    tokio::spawn(async move {
        let _turn = turn;
        sign_in.await
    })
    .await
    .unwrap_or_else(|_| Err(AppError::internal("the Fortuneo sign-in panicked")))
}

/// Sends the credentials to Fortuneo, once, and settles the attempt they count as.
async fn ask(
    state: &AppState,
    credentials: &Credentials,
    attempt: Option<&Attempt>,
    member_id: i64,
) -> AppResult<SidecarInitiate> {
    let body = json!({ "login": credentials.login, "password": credentials.password });
    let answer = flow::ask(&client(state), &LOGIN, &body).await;
    let noted = match (&answer, attempt) {
        (Ok(_), Some(attempt)) => remembered::accepted(state, BANK, member_id, attempt).await,
        (Ok(_), None) => remembered::typed_accepted(state, BANK, member_id, credentials).await,
        (Err(failure), None) if failure.password_accepted() => {
            remembered::typed_accepted(state, BANK, member_id, credentials).await
        }
        (Err(_), _) => Ok(()),
    };
    // What is stored must not cost the member the code.
    if let Err(e) = noted {
        tracing::warn!("Fortuneo credentials not updated (member={member_id}): {e}");
    }
    match (answer, attempt) {
        (Err(failure), Some(attempt)) => {
            let shown = remembered::failed(state, BANK, member_id, attempt, failure).await?;
            Err(shown.into())
        }
        (answer, _) => Ok(answer?),
    }
}

/// Stores the session, or waits for its code. `kept` is stored with the session, never before.
async fn open(
    state: &AppState,
    answer: SidecarInitiate,
    sign_in: SignIn,
    kept: Option<&Credentials>,
    member_id: i64,
) -> AppResult<AuthInitResponse> {
    let encrypted = kept.map(|c| c.encrypt(state)).transpose()?;
    let response = flow::open(
        state,
        &template(),
        &LOGIN,
        answer,
        member_id,
        sign_in,
        encrypted,
    )
    .await?;
    if response.mfa_required
        && let Some(process_id) = &response.process_id
    {
        let now = state.clock.now();
        let pending = &logins(state).pending;
        pending.evict_expired(now);
        pending.put(
            process_id.clone(),
            Pending {
                // Blank when nothing is to be remembered: `complete_auth` needs to know that too.
                login: kept.map(|c| c.login.clone()).unwrap_or_default(),
                password: kept.map(|c| c.password.clone()).unwrap_or_default(),
                site: None,
                expires_at: now + PENDING_TTL,
                member_id,
                generation: 0,
            },
        );
        // Disconnected while Fortuneo was answering: nothing is kept in memory either.
        let removals = &state.connectors.removals;
        if removals.removed_since(sign_in, BANK.as_str(), member_id) {
            pending.remove(process_id);
        }
    }
    Ok(response)
}

pub async fn complete_auth(
    state: &AppState,
    process_id: &str,
    code: &str,
    member_id: i64,
) -> AppResult<SessionStatusResponse> {
    let logins = logins(state);
    let now = state.clock.now();
    let pending = logins
        .pending
        .get(process_id)
        .filter(|p| p.expires_at > now);
    let refused = match &pending {
        Some(pending) => pending.member_id != member_id,
        // Picsou restarted since the password: nobody knows any more whether the member asked to
        // remember it, and storing the session would erase what is remembered.
        None => template()
            .find(state, member_id)
            .await?
            .is_some_and(|s| s.encrypted_credentials.is_some()),
    };
    if refused {
        return Err(error(
            SidecarErrorCode::AuthAttemptExpired,
            "Fortuneo authentication attempt expired",
        )
        .into());
    }
    let credentials = pending
        .filter(|p| !p.password.is_empty())
        .map(|p| Credentials::new(p.login.as_str(), p.password.as_str()).encrypt(state))
        .transpose()?;
    let session = flow::complete_with(
        state,
        &client(state),
        &template(),
        &LOGIN,
        CODE_TIMEOUT,
        &json!({ "processId": process_id, "code": code }),
        member_id,
        credentials,
    )
    .await;
    // The sidecar takes a code once, right or wrong.
    logins.pending.remove(process_id);
    Ok(status_of(state, Some(&session?)))
}

fn status_of(state: &AppState, session: Option<&SidecarSession>) -> SessionStatusResponse {
    let known = session.map_or_else(Remembered::default, |s| remembered::remembered(state, s));
    // Counted before it is sent: an attempt still under way has not gone unanswered yet.
    let under_way = session.is_some_and(|s| logins(state).signing_in().contains(&s.member_id));
    SessionStatusResponse {
        credentials_remembered: Some(known.password),
        login_remembered: Some(known.login),
        reconnect_unanswered: Some(known.unanswered && !under_way),
        ..session.map_or_else(SessionStatusResponse::inactive, SessionStatusResponse::of)
    }
}

pub async fn queue_sync(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    let session = template().queue(state, member_id, false).await?;
    Ok(status_of(state, Some(&session)))
}

pub async fn get_status(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    let session = template().find(state, member_id).await?;
    Ok(status_of(state, session.as_ref()))
}

/// Whether a stored session was there to delete. The remembered credentials go with it, and so
/// do the ones of a login still waiting for its code.
pub async fn clear_session(state: &AppState, member_id: i64) -> AppResult<bool> {
    let removed = template().clear(state, member_id).await?;
    forget_member(state, member_id);
    Ok(removed)
}

/// Drops the credentials of the member's logins waiting for their code.
pub fn forget_member(state: &AppState, member_id: i64) {
    logins(state).pending.forget_member(member_id);
}

pub async fn recover_interrupted_syncs(state: &AppState) -> sqlx::Result<u64> {
    template().recover_interrupted(state).await
}

/// The daily scheduler's entry (track T8).
pub async fn resync_reporting(state: &AppState, member_id: i64) -> SourceSyncResult {
    template().resync_reporting(state, member_id).await
}

fn invalid(message: &str) -> SyncError {
    error(SidecarErrorCode::InvalidData, message)
}

fn incomplete(message: &str) -> SyncError {
    error(SidecarErrorCode::PortfolioIncomplete, message)
}

async fn prepare_accounts(
    state: &AppState,
    fetched: Vec<Option<AccountData>>,
) -> Result<Vec<PreparedAccount>, SyncError> {
    if fetched.is_empty() {
        return Err(incomplete(
            "Fortuneo returned no complete portfolio accounts",
        ));
    }
    let mut external_ids = HashSet::new();
    let mut prepared = Vec::with_capacity(fetched.len());
    for account in fetched {
        let Some(account) = account.filter(|a| a.snapshot_complete) else {
            return Err(incomplete("Fortuneo returned an incomplete portfolio"));
        };
        let external_id = stable_external_id(account.external_id.as_deref())?;
        if !external_ids.insert(external_id.clone()) {
            return Err(invalid("Fortuneo returned duplicate accounts"));
        }
        let Some(account_type) = account.account_type.filter(|t| {
            matches!(
                t,
                AccountType::Pea
                    | AccountType::CompteTitres
                    | AccountType::Checking
                    | AccountType::Savings
                    | AccountType::AssuranceVie
                    | AccountType::Per
            )
        }) else {
            return Err(invalid("Fortuneo returned an unsupported account type"));
        };
        let balance_only = matches!(account_type, AccountType::AssuranceVie | AccountType::Per);
        let Some(balance_eur) = account.balance_eur else {
            return Err(invalid("Fortuneo returned incomplete account values"));
        };
        let cash_balance = match (account.cash_balance, balance_only) {
            (Some(cash), _) => Some(cash),
            (None, true) => None,
            (None, false) => return Err(invalid("Fortuneo returned incomplete account values")),
        };
        let (positions, cash_balance, invested_amount_eur) = if balance_only {
            // A life insurance or a PER has one number: no cash is invented for it. Funds are
            // optional; None means they were not read, so stored holdings stay untouched.
            match account.positions {
                None => (None, None, None),
                Some(raw) => {
                    let positions = prepare_positions(state, raw).await?;
                    let position_value: Decimal =
                        positions.iter().map(|p| p.current_value_eur).sum();
                    if (position_value - balance_eur).abs() > Decimal::new(5, 2) {
                        return Err(incomplete("Fortuneo returned an incomplete portfolio"));
                    }
                    let invested = if positions.is_empty() {
                        None
                    } else {
                        Some(invested_amount(balance_eur, Decimal::ZERO, &positions))
                    };
                    (Some(positions), None, invested)
                }
            }
        } else {
            let Some(raw_positions) = account.positions else {
                return Err(invalid("Fortuneo returned incomplete account values"));
            };
            let positions = prepare_positions(state, raw_positions).await?;
            let cash_balance = cash_balance.unwrap_or_default();
            if matches!(account_type, AccountType::Checking | AccountType::Savings) {
                // The whole balance is cash: nothing to reconcile against positions.
                if !positions.is_empty() {
                    return Err(invalid("Fortuneo returned positions for a cash account"));
                }
                if !money_close(cash_balance, balance_eur) {
                    return Err(invalid(
                        "Fortuneo returned a cash account whose balance does not match its cash",
                    ));
                }
                (Some(positions), Some(cash_balance), Some(balance_eur))
            } else {
                let position_value: Decimal = positions.iter().map(|p| p.current_value_eur).sum();
                if !money_close(position_value, balance_eur - cash_balance) {
                    return Err(incomplete("Fortuneo returned an incomplete portfolio"));
                }
                let invested = invested_amount(balance_eur, cash_balance, &positions);
                (Some(positions), Some(cash_balance), Some(invested))
            }
        };
        let transactions = prepare_transactions(state, account.transactions).await?;
        prepared.push(PreparedAccount {
            external_id,
            name: limit(account.name.as_deref(), 100, "Fortuneo account"),
            account_type,
            balance_eur,
            cash_balance,
            invested_amount_eur,
            positions,
            transactions,
            cash_movements: account.cash_movements,
        });
    }
    Ok(prepared)
}

async fn prepare_transactions(
    state: &AppState,
    raw: Option<Vec<Option<Transaction>>>,
) -> Result<Vec<PreparedTransaction>, SyncError> {
    let raw = raw.unwrap_or_default();
    let mut prepared = Vec::with_capacity(raw.len());
    for tx in raw {
        let Some((tx, date, amount)) = tx.and_then(|t| {
            let (date, amount) = (t.date?, t.amount?);
            Some((t, date, amount))
        }) else {
            return Err(invalid("Fortuneo returned an incomplete transaction"));
        };
        let external_id = normalize_optional(tx.external_id.as_deref());
        let kind = normalize_optional(tx.kind.as_deref());
        let tx_type = validated_tx_type(tx.tx_type.as_deref())?;
        let isin = normalize_isin(tx.isin.as_deref())?;
        let ticker = match &isin {
            Some(isin) => Some(ticker_of(state, isin).await),
            None => None,
        };
        prepared.push(PreparedTransaction {
            date,
            label: tx.label,
            amount,
            category: tx.category,
            external_id,
            kind,
            tx_type,
            quantity: tx.quantity,
            unit_price: tx.unit_price,
            fees: tx.fees,
            isin,
            ticker,
        });
    }
    Ok(prepared)
}

/// None is a legitimate type (the sidecar leaves an unrecognised operation untyped); an unknown
/// value means the two sides disagree on the contract.
fn validated_tx_type(raw: Option<&str>) -> Result<Option<TransactionType>, SyncError> {
    normalize_optional(raw)
        .map(|value| {
            value
                .parse::<TransactionType>()
                .map_err(|_| invalid("Fortuneo returned an unknown transaction type"))
        })
        .transpose()
}

/// Trims an optional provider string; blank or longer than 100 means absent, never a placeholder.
fn normalize_optional(value: Option<&str>) -> Option<String> {
    let trimmed = java_trim(value?);
    if trimmed.is_empty() || trimmed.encode_utf16().count() > 100 {
        return None;
    }
    Some(trimmed.to_owned())
}

/// The ticker the ISIN resolves to, as the positions get it, so a trade and the holding it built
/// land on the same ticker; the ISIN itself when nothing resolves.
async fn ticker_of(state: &AppState, isin: &str) -> String {
    let resolved = state.connectors.seams.isin.resolve(isin).await;
    if resolved.ticker.trim().is_empty() {
        limit(Some(isin), MAX_TICKER_LENGTH, isin)
    } else {
        limit(Some(resolved.ticker.trim()), MAX_TICKER_LENGTH, isin)
    }
}

async fn prepare_positions(
    state: &AppState,
    raw: Vec<Option<Position>>,
) -> Result<Vec<PreparedPosition>, SyncError> {
    let mut positions: Vec<PreparedPosition> = Vec::new();
    for position in raw {
        let Some((position, quantity, current_value_eur)) = position.and_then(|p| {
            let (quantity, value) = (p.quantity?, p.current_value_eur?);
            Some((p, quantity, value))
        }) else {
            return Err(invalid("Fortuneo returned an incomplete position"));
        };
        if quantity.is_zero() {
            continue;
        }
        let currency = normalize_currency(position.quote_currency.as_deref())?;
        if position.current_price.is_some() && currency.is_none() {
            return Err(invalid("Fortuneo returned a quote without its currency"));
        }
        let ticker = resolve_ticker(state, &position).await?;
        let resolved = PreparedPosition {
            name: limit(position.label.as_deref(), 100, &ticker),
            ticker: ticker.clone(),
            isin: crate::ledger::model::normalize_isin(position.isin.as_deref()),
            quantity,
            average_buy_in_eur: position.buying_price_eur,
            current_price: position.current_price,
            quote_currency: currency,
            current_value_eur,
            pnl_eur: position.pnl_eur,
        };
        match positions.iter_mut().find(|p| p.ticker == ticker) {
            Some(existing) => *existing = merge_positions(existing, resolved)?,
            None => positions.push(resolved),
        }
    }
    positions.retain(|p| !p.quantity.is_zero());
    Ok(positions)
}

async fn resolve_ticker(state: &AppState, position: &Position) -> Result<String, SyncError> {
    let mut ticker = clean(position.symbol.as_deref());
    let isin = normalize_isin(position.isin.as_deref())?;
    if let Some(isin) = &isin {
        let resolved = state.connectors.seams.isin.resolve(isin).await;
        if !resolved.ticker.trim().is_empty() {
            ticker = Some(resolved.ticker.trim().to_owned());
        }
    }
    let too_long = |t: &Option<String>| {
        t.as_ref()
            .is_none_or(|t| t.encode_utf16().count() > MAX_TICKER_LENGTH)
    };
    if too_long(&ticker)
        && let Some(isin) = isin.filter(|i| i.len() <= MAX_TICKER_LENGTH)
    {
        ticker = Some(isin);
    }
    if too_long(&ticker) {
        return Err(invalid(
            "Fortuneo returned an invalid instrument identifier",
        ));
    }
    Ok(ticker.unwrap_or_default())
}

fn normalize_isin(raw: Option<&str>) -> Result<Option<String>, SyncError> {
    let Some(isin) = clean(raw) else {
        return Ok(None);
    };
    let isin = isin.to_uppercase();
    if !ISIN.is_match(&isin) {
        return Err(invalid("Fortuneo returned an invalid ISIN"));
    }
    Ok(Some(isin))
}

fn normalize_currency(raw: Option<&str>) -> Result<Option<String>, SyncError> {
    let Some(currency) = clean(raw) else {
        return Ok(None);
    };
    let currency = currency.to_uppercase();
    if !CURRENCY.is_match(&currency) {
        return Err(invalid("Fortuneo returned an invalid quote currency"));
    }
    Ok(Some(currency))
}

fn merge_positions(
    left: &PreparedPosition,
    right: PreparedPosition,
) -> Result<PreparedPosition, SyncError> {
    if left.quote_currency != right.quote_currency {
        return Err(invalid("Fortuneo returned conflicting quote currencies"));
    }
    let quantity = left.quantity + right.quantity;
    Ok(PreparedPosition {
        ticker: left.ticker.clone(),
        isin: left.isin.clone().or(right.isin),
        name: right.name,
        quantity,
        average_buy_in_eur: weighted_average(
            left.average_buy_in_eur,
            left.quantity,
            right.average_buy_in_eur,
            right.quantity,
            quantity,
        ),
        current_price: weighted_average(
            left.current_price,
            left.quantity,
            right.current_price,
            right.quantity,
            quantity,
        ),
        quote_currency: left.quote_currency.clone(),
        current_value_eur: left.current_value_eur + right.current_value_eur,
        pnl_eur: sum_complete(left.pnl_eur, right.pnl_eur),
    })
}

/// Cash plus each line's cost basis; the balance itself as soon as one line has none.
fn invested_amount(
    balance_eur: Decimal,
    cash_balance: Decimal,
    positions: &[PreparedPosition],
) -> Decimal {
    let mut invested = cash_balance;
    for position in positions {
        let cost_basis = match (position.average_buy_in_eur, position.pnl_eur) {
            (Some(average), _) => average * position.quantity,
            (None, Some(pnl)) => position.current_value_eur - pnl,
            (None, None) => return balance_eur,
        };
        invested += cost_basis;
    }
    invested
}

/// Daily prices for every instrument the import holds or traded, sold-out lines included, so the
/// reconstruction has something to value its days with. As the IBKR sync does, each instrument is
/// asked from its own first operation, not a trailing year: the replay walks from the first trade,
/// and a day with a held line it cannot price is not drawn. The operations are the ones this
/// response carries and the ones already stored for the account, within its own account: an
/// empty answer (or one without stable ids) is not reconstructed (`after_commit`), but
/// its prices are fetched for the next sync that returns operations. A held line
/// no operation names is asked from the account's first operation on an instrument, a year back
/// when the account has none. Outside any transaction, and never fatal:
/// the prices draw the history, they are not the import.
async fn backfill_prices(state: &AppState, prepared: &[PreparedAccount], member_id: i64) {
    let year_ago = {
        let today = state.clock.today();
        today.checked_sub_months(Months::new(12)).unwrap_or(today)
    };
    let mut first: BTreeMap<String, NaiveDate> = BTreeMap::new();
    let mut conn = state.db.pool_handle();
    for account in prepared {
        // Per account: a line held here is never dated by another account's trades of it.
        let mut own: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for tx in &account.transactions {
            if let Some(ticker) = tx.ticker.as_deref() {
                note_first_day(&mut own, ticker, tx.date);
            }
        }
        // Cash accounts hold no instrument: their stored rows cannot date one.
        if matches!(
            account.account_type,
            AccountType::Pea | AccountType::CompteTitres
        ) {
            match stored_operations(&mut conn, &account.external_id, member_id).await {
                Ok(stored) => {
                    for (ticker, day) in stored {
                        note_first_day(&mut own, &ticker, day);
                    }
                }
                Err(e) => tracing::warn!(
                    "Fortuneo: stored operations not read for the price backfill: {e}"
                ),
            }
        }
        let opened = own.values().min().copied().unwrap_or(year_ago);
        for position in account.positions.iter().flatten() {
            // A position and its trades resolve their ISIN through the same resolver, so they
            // share their ticker.
            let day = own
                .get(&position.ticker.trim().to_uppercase())
                .copied()
                .unwrap_or(opened);
            note_first_day(&mut own, &position.ticker, day);
        }
        for (key, day) in own {
            note_first_day(&mut first, &key, day);
        }
    }
    // A line that follows another instrument's price (#1034) needs that instrument's history from
    // the line's first day.
    match crate::accounts::price_alias::aliases_of(&mut conn, member_id).await {
        Ok(aliases) => {
            let followed: Vec<(String, NaiveDate)> = first
                .iter()
                .filter_map(|(ticker, day)| {
                    aliases.get(ticker).map(|target| (target.clone(), *day))
                })
                .collect();
            for (target, day) in followed {
                note_first_day(&mut first, &target, day);
            }
        }
        Err(e) => tracing::warn!("Fortuneo price aliases unavailable for the backfill: {e}"),
    }
    // One backfill per first day: from one earlier start, an instrument first traded later would
    // never read as covered and would be fetched again on every sync.
    let mut by_start: BTreeMap<NaiveDate, BTreeSet<String>> = BTreeMap::new();
    for (ticker, day) in first {
        by_start.entry(day).or_default().insert(ticker);
    }
    for (from, tickers) in by_start {
        match state
            .connectors
            .seams
            .price_backfill
            .backfill(&tickers, from)
            .await
        {
            Ok(saved) => tracing::info!(
                "Fortuneo backfilled {saved} price(s) for {} instrument(s)",
                tickers.len()
            ),
            Err(e) => tracing::warn!(
                "Fortuneo price backfill failed; the reconstructed history will be shorter: {e}"
            ),
        }
    }
}

/// The ticker and date of each synced operation on an instrument already stored for the
/// member's account with this provider id; none when the account is new.
async fn stored_operations(
    conn: &mut DbHandle<'_>,
    external_id: &str,
    member_id: i64,
) -> sqlx::Result<Vec<(String, NaiveDate)>> {
    let Some(account) =
        crate::ledger::accounts::find_by_external_id_and_member(&mut *conn, external_id, member_id)
            .await?
    else {
        return Ok(Vec::new());
    };
    Ok(
        transactions::find_synced_by_account(&mut *conn, account.id, None)
            .await?
            .into_iter()
            .filter_map(|row| row.ticker.map(|ticker| (ticker, row.date)))
            .collect(),
    )
}

/// Keys are upper-cased, as the backfill and the alias table store them.
fn note_first_day(first: &mut BTreeMap<String, NaiveDate>, ticker: &str, day: NaiveDate) {
    let ticker = ticker.trim().to_uppercase();
    if ticker.is_empty() {
        return;
    }
    first
        .entry(ticker)
        .and_modify(|first| *first = (*first).min(day))
        .or_insert(day);
}

fn color_for(account_type: AccountType) -> &'static str {
    match account_type {
        AccountType::Pea => "#10b981",
        AccountType::CompteTitres => "#3b82f6",
        AccountType::Checking => "#f59e0b",
        AccountType::Savings | AccountType::AssuranceVie | AccountType::Per => "#8b5cf6",
        _ => "#6b7280",
    }
}

async fn upsert_account(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    data: &PreparedAccount,
    member_id: i64,
    synced_at: DateTime<Utc>,
) -> JobResult<()> {
    let account = PortfolioAccount {
        external_id: &data.external_id,
        name: &data.name,
        account_type: data.account_type,
        provider: PROVIDER,
        color: color_for(data.account_type),
        balance_eur: data.balance_eur,
        cash_balance: data.cash_balance,
        invested_eur: data.invested_amount_eur.unwrap_or(data.balance_eur),
    };
    let Some(saved) =
        portfolio::upsert_account(state, conn, member_id, &account, synced_at).await?
    else {
        return Ok(());
    };
    let now = state.clock.now();
    let today = state.clock.today();
    if let Some(positions) = &data.positions {
        let drafts: Vec<HoldingDraft> = positions
            .iter()
            .map(|p| HoldingDraft {
                ticker: p.ticker.clone(),
                isin: p.isin.clone(),
                name: Some(p.name.clone()),
                quantity: p.quantity,
                average_buy_in: p.average_buy_in_eur,
                current_price: p.current_price,
                quote_currency: p.quote_currency.clone(),
                provider_value_eur: Some(p.current_value_eur),
                provider_pnl_eur: p.pnl_eur,
                last_synced_at: Some(synced_at),
                ..HoldingDraft::default()
            })
            .collect();
        holdings::replace_all(&mut *conn, saved.id, &drafts, now).await?;
    }
    sync_transactions(conn, &saved, &data.transactions, today, now).await?;
    if let Some(movements) = &data.cash_movements {
        cash::sync_transfers(conn, &saved, movements, now).await?;
    }
    let invested = if let Some(invested) = data.invested_amount_eur {
        Some(invested)
    } else if data.positions.is_none()
        && !holdings::find_by_account(&mut *conn, saved.id)
            .await?
            .is_empty()
    {
        snapshots::find_by_account(&mut *conn, saved.id)
            .await?
            .last()
            .map(|s| s.invested_amount)
    } else {
        None
    };
    match invested {
        Some(invested) => {
            snapshots::upsert(&mut *conn, saved.id, data.balance_eur, invested, today, now).await?;
        }
        None => {
            // No cost basis from the provider: let the ledger derive it, as the other
            // balance-only connectors do (the snapshot column is NOT NULL).
            let ctx = SnapshotContext {
                prices: &*state.ledger.prices,
                today,
                now,
            };
            valuation::upsert_snapshot(&mut *conn, &ctx, &saved, data.balance_eur, today).await?;
        }
    }
    // A sync writes one point dated today; `Strategy::after_commit` rebuilds the days before from
    // the synced ledger in its own transaction so a reconstruction failure never rolls back the
    // import.
    Ok(())
}

/// Reconciled by id when every row carries Fortuneo's stable identifier; the rolling window
/// otherwise, since without ids a re-sent row cannot be told from a new one. An empty answer
/// leaves the stored history alone: it far more likely means nothing was fetched.
async fn sync_transactions(
    conn: &mut DbHandle<'_>,
    account: &Account,
    rows: &[PreparedTransaction],
    today: NaiveDate,
    now: DateTime<Utc>,
) -> JobResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let dividend_categories = writer::dividend_categories(&mut *conn, account.member_id).await?;
    if rows.iter().all(|tx| tx.external_id.is_some()) {
        reconcile_full_history(conn, account, rows, today, now, &dividend_categories).await
    } else {
        tracing::info!(
            "Fortuneo returned transactions without stable ids; falling back to the {TRANSACTION_WINDOW_DAYS}-day window import"
        );
        replace_recent_transactions(conn, account, rows, today, now, &dividend_categories).await
    }
}

fn description_of(tx: &PreparedTransaction) -> String {
    limit(tx.label.as_deref(), 255, "Fortuneo transaction")
}

/// The provider's own label for the instrument, kept only where there is an instrument.
fn instrument_name_of(tx: &PreparedTransaction) -> Option<String> {
    tx.isin
        .as_ref()
        .map(|_| limit(tx.label.as_deref(), 100, "Fortuneo instrument"))
}

fn new_row(account: &Account, tx: &PreparedTransaction) -> NewTransaction {
    let mut row = NewTransaction::new(account.id, tx.date, description_of(tx), tx.amount);
    row.external_id.clone_from(&tx.external_id);
    row.category.clone_from(&tx.category);
    row.kind.clone_from(&tx.kind);
    row.tx_type = tx.tx_type;
    row.ticker.clone_from(&tx.ticker);
    row.name = instrument_name_of(tx);
    row.quantity = tx.quantity;
    row.price_per_unit = tx.unit_price;
    row.fees = tx.fees;
    row
}

/// Reconciles the reported history with the stored one by id. Deletion is bounded to the dates
/// the response covers, from its oldest entry to today: the feed is authoritative up to now, so a
/// newer stored row is one the provider stopped showing, while older history stays.
async fn reconcile_full_history(
    conn: &mut DbHandle<'_>,
    account: &Account,
    rows: &[PreparedTransaction],
    today: NaiveDate,
    now: DateTime<Utc>,
    dividend_categories: &HashSet<i64>,
) -> JobResult<()> {
    // A repeated id is not a reason to fail: the last occurrence wins, in the first one's place.
    let mut order: Vec<&str> = Vec::new();
    let mut reported: HashMap<&str, &PreparedTransaction> = HashMap::new();
    for tx in rows {
        let id = tx.external_id.as_deref().unwrap_or_default();
        if reported.insert(id, tx).is_none() {
            order.push(id);
        }
    }
    let from = rows.iter().map(|tx| tx.date).min().unwrap_or(today);
    let stored = transactions::find_synced_by_account(&mut *conn, account.id, None).await?;
    let mut stored_by_id = HashMap::new();
    let mut obsolete = Vec::new();
    for row in stored {
        // A transfer comes from the cash page, which reconciles its own rows (`cash`).
        if cash::is_transfer_id(row.external_id.as_deref()) {
            continue;
        }
        if let Some(id) = row.external_id.clone()
            && reported.contains_key(id.as_str())
        {
            stored_by_id.insert(id, row);
            continue;
        }
        if row.date >= from && row.date <= today {
            obsolete.push(row);
        }
    }
    // An obsolete row is often the same payment sent again with an id it lacked before: it takes
    // the id, and keeps what it carries.
    let mut obsolete = StoredByContent::of(obsolete);
    let mut upserts = Vec::with_capacity(order.len());
    for id in order {
        let tx = reported[id];
        let stored = stored_by_id
            .remove(id)
            .or_else(|| obsolete.take(tx.date, tx.amount, &description_of(tx)));
        upserts.push(upsert_of(account, stored, tx, dividend_categories));
    }
    writer::reconcile_history(conn, &obsolete.left(), &upserts, now).await?;
    Ok(())
}

/// The write of a reported operation: the stored row brought up to date where it stands, or a new
/// one.
fn upsert_of(
    account: &Account,
    stored: Option<StoredTransaction>,
    tx: &PreparedTransaction,
    dividend_categories: &HashSet<i64>,
) -> Upsert {
    let Some(mut row) = stored else {
        let mut row = new_row(account, tx);
        row.budget_neutral = writer::is_internal(account.account_type, &row);
        return Upsert::Insert(Box::new(row));
    };
    let read_category = row.category_id;
    let recognition = Recognition::of(&row);
    let was_internal = writer::is_internal(account.account_type, &row);
    row.external_id.clone_from(&tx.external_id);
    row.date = tx.date;
    row.description = description_of(tx);
    row.amount = tx.amount;
    row.category.clone_from(&tx.category);
    row.kind.clone_from(&tx.kind);
    row.tx_type = tx.tx_type;
    row.ticker.clone_from(&tx.ticker);
    row.name = instrument_name_of(tx);
    row.quantity = tx.quantity;
    row.price_per_unit = tx.unit_price;
    row.fees = tx.fees;
    if let Some(recognition) = recognition {
        recognition.restore_on(&mut row, dividend_categories);
    }
    // Rows stored before the flag was written get it here. A row filed by hand keeps
    // its place, and a flag this rule did not set is never cleared.
    if writer::is_internal(account.account_type, &row) {
        row.budget_neutral |= !row.category_manual;
    } else if was_internal {
        row.budget_neutral = false;
    }
    Upsert::Update {
        row: Box::new(row),
        read_category,
    }
}

/// Replaces the trailing window of synced rows, keeping older history and manual rows; only what
/// falls inside the window is inserted, or every older row would be appended again each sync. An
/// operation sent again is the stored row, told by its day, amount and label.
async fn replace_recent_transactions(
    conn: &mut DbHandle<'_>,
    account: &Account,
    rows: &[PreparedTransaction],
    today: NaiveDate,
    now: DateTime<Utc>,
    dividend_categories: &HashSet<i64>,
) -> JobResult<()> {
    let cutoff = today - Days::new(TRANSACTION_WINDOW_DAYS);
    let stored = transactions::find_synced_by_account(&mut *conn, account.id, Some(cutoff))
        .await?
        .into_iter()
        .filter(|row| !cash::is_transfer_id(row.external_id.as_deref()))
        .collect();
    let mut stored = StoredByContent::of(stored);
    let mut upserts = Vec::new();
    for tx in rows.iter().filter(|tx| tx.date >= cutoff) {
        // Some of these rows carry an id and others none: none is stored.
        let tx = PreparedTransaction {
            external_id: None,
            ..tx.clone()
        };
        let row = stored.take(tx.date, tx.amount, &description_of(&tx));
        upserts.push(upsert_of(account, row, &tx, dividend_categories));
    }
    writer::reconcile_history(conn, &stored.left(), &upserts, now).await?;
    Ok(())
}

fn stable_external_id(raw: Option<&str>) -> Result<String, SyncError> {
    let cleaned =
        clean(raw).ok_or_else(|| invalid("Fortuneo returned an invalid account identifier"))?;
    let external_id = if cleaned.starts_with("ft_") {
        cleaned
    } else {
        format!("ft_{cleaned}")
    };
    if external_id.encode_utf16().count() > 100 {
        return Err(invalid("Fortuneo returned an invalid account identifier"));
    }
    Ok(external_id)
}
