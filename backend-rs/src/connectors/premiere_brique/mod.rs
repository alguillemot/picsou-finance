//! La Première Brique (LPB), real-estate crowdlending, through the `premiere-brique-auth`
//! sidecar. A login is a single call: e-mail and password, no second factor, and the sidecar
//! hands back the browser's cookies as the session. Nothing logs in again on its own: LPB's form
//! carries a reCAPTCHA, so an expired session waits for the member and `CAPTCHA_BLOCKED` is never
//! retried. The session is rewritten on every read, so each import stores the refreshed one.
//!
//! Picsou Desktop ships no such browser: the member signs in on LPB's page in a native window
//! (`webview`) and the exports are read by `native_sidecars::premiere_brique`.
//!
//! An import writes one `CROWDFUNDING` account with a line per loan still owing capital and per
//! subscription to a project still collecting (LPB lists the loan only once the collection
//! closes), and the wallet as a `CHECKING` account. Values are LPB's own figures: the capital
//! still owed, the amount subscribed, the wallet's balance. The accounts per loan earlier imports
//! wrote are removed by the next one.

mod history;
mod loans;
mod names;
mod portfolio;
mod sync;
mod wallet;
mod webview;

use axum::Json as AxumJson;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

pub use names::display_name;
pub(crate) use sync::project_key;

/// The ticker of the loans account's line for a loan, from its product and project key: the
/// same function writes the line.
pub fn line_ticker(product: &str, project_key: &str) -> String {
    portfolio::loan_ticker(&(product.to_owned(), project_key.to_owned()))
}
pub use sync::{get_status, queue_sync, recover_interrupted_syncs, resync_reporting};
pub use webview::{close as close_windows, forget_member};

use super::sidecar::SessionStatusResponse;
use super::sidecar::keypad::no_store;
use super::sidecar::web::consume;
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::http::client_ip::ClientIp;
use crate::http::json::{Errors, Json, Validate};
use crate::http::rate_limit::policies;
use crate::routes::Routes;

const AUTH_RATE_LIMITED: &str =
    "Too many La Première Brique sign-in attempts. Please wait before retrying.";
const SYNC_RATE_LIMITED: &str =
    "Too many La Première Brique synchronization requests. Please wait before retrying.";

pub fn register(routes: &mut Routes) {
    routes
        .post("/api/premiere-brique/auth", authenticate)
        .post("/api/premiere-brique/webview/start", webview_start)
        .get(
            "/api/premiere-brique/webview/status/{processId}",
            webview_status,
        )
        .post(
            "/api/premiere-brique/webview/cancel/{processId}",
            webview_cancel,
        )
        .post("/api/premiere-brique/sync", sync_now)
        .get("/api/premiere-brique/status", status)
        .delete("/api/premiere-brique/session", clear);
}

/// The e-mail address and password of the member's LPB account (an account opened with Google,
/// Apple or LinkedIn sets a password through LPB's "Mot de passe oublié" first).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthenticateRequest {
    email: Option<String>,
    password: Option<String>,
}

impl Validate for AuthenticateRequest {
    fn validate(&self, e: &mut Errors) {
        let (email, password) = (self.email.as_deref(), self.password.as_deref());
        // The sidecar's own bounds, so a request it would refuse never spends a sign-in.
        e.not_blank("email", email).size("email", email, 3, 254);
        e.not_blank("password", password)
            .size("password", password, 1, 200);
    }
}

/// Throttled per IP: a refused attempt costs a reCAPTCHA. The body is validated first, so a
/// malformed request spends neither a token nor the sidecar's only browser.
async fn authenticate(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
    Json(req): Json<AuthenticateRequest>,
) -> AppResult<AxumJson<SessionStatusResponse>> {
    consume(
        &state,
        &policies::PREMIERE_BRIQUE_AUTH,
        &ip,
        AUTH_RATE_LIMITED,
    )?;
    let status = sync::authenticate(
        &state,
        &req.email.unwrap_or_default(),
        &req.password.unwrap_or_default(),
        auth.member_id,
    )
    .await?;
    Ok(AxumJson(status))
}

/// Opens LPB's sign-in page in a native window (Picsou Desktop only).
async fn webview_start(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
) -> AppResult<Response> {
    consume(
        &state,
        &policies::PREMIERE_BRIQUE_WEBVIEW,
        &ip,
        AUTH_RATE_LIMITED,
    )?;
    Ok(no_store(webview::start(&state, auth.member_id).await?))
}

async fn webview_status(
    State(state): State<AppState>,
    auth: Auth,
    Path(process_id): Path<String>,
) -> AppResult<Response> {
    validate_process_id(&process_id)?;
    Ok(no_store(
        webview::status(&state, &process_id, auth.member_id).await?,
    ))
}

async fn webview_cancel(
    State(state): State<AppState>,
    auth: Auth,
    Path(process_id): Path<String>,
) -> AppResult<Response> {
    validate_process_id(&process_id)?;
    Ok(no_store(
        webview::cancel(&state, &process_id, auth.member_id).await?,
    ))
}

/// The id goes into the path of the call to the bridge.
fn validate_process_id(process_id: &str) -> AppResult<()> {
    let valid = (1..=128).contains(&process_id.len())
        && process_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        return Ok(());
    }
    Err(AppError::BadRequest(
        "The La Première Brique request is not valid".to_owned(),
    ))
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

/// Forgets the stored session in Picsou only: LPB's own session is not signed out.
async fn clear(State(state): State<AppState>, auth: Auth) -> AppResult<StatusCode> {
    sync::clear_session(&state, auth.member_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
