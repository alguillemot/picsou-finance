//! The login most sidecars share: /initiate with the user's secret, an optional /complete with a
//! one-time code, then the session stored encrypted and its first import queued.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::client::SidecarClient;
use super::error::SyncError;
use super::removals::SignIn;
use super::session::SidecarSession;
use super::template::{SyncStrategy, SyncTemplate, error};
use super::web::{AuthInitResponse, SidecarInitiate, SidecarSessionState};
use crate::AppState;
use crate::error::AppResult;
use crate::ledger::sidecar::SidecarErrorCode;

/// What one bank's login calls are named and mean.
pub struct Login {
    pub timeout: Duration,
    pub initiate_message: &'static str,
    pub complete_message: &'static str,
    /// "<Bank> did not return a session".
    pub no_session: &'static str,
    /// What a bare 401 on /complete means (usually INVALID_OTP).
    pub complete_failure: Option<SidecarErrorCode>,
}

/// POST /initiate; a login that needs no second factor stores its session at once.
pub async fn initiate<S: SyncStrategy, B: Serialize + ?Sized>(
    state: &AppState,
    client: &SidecarClient,
    template: &SyncTemplate<S>,
    login: &Login,
    body: &B,
    member_id: i64,
) -> AppResult<AuthInitResponse> {
    let sign_in = template.sign_in(state, member_id);
    let result = ask(client, login, body).await?;
    open(state, template, login, result, member_id, sign_in, None).await
}

/// The call to /initiate alone, for a connector that acts on its failure.
pub async fn ask<B: Serialize + ?Sized>(
    client: &SidecarClient,
    login: &Login,
    body: &B,
) -> Result<SidecarInitiate, SyncError> {
    client
        .post(
            "/initiate",
            body,
            login.timeout,
            login.initiate_message,
            Some(SidecarErrorCode::InvalidCredentials),
        )
        .await
}

/// What follows an accepted /initiate: the session stored with `credentials` (encrypted) and
/// queued, or the sign-in kept until its code.
pub async fn open<S: SyncStrategy>(
    state: &AppState,
    template: &SyncTemplate<S>,
    login: &Login,
    result: SidecarInitiate,
    member_id: i64,
    sign_in: SignIn,
    credentials: Option<String>,
) -> AppResult<AuthInitResponse> {
    if !result.mfa_required {
        let session = non_blank(result.session_state, login.no_session)?;
        store(state, template, member_id, sign_in, session, credentials).await?;
    } else {
        template.wait_for_code(state, member_id, result.process_id.as_deref(), sign_in);
    }
    Ok(AuthInitResponse {
        process_id: result.process_id,
        mfa_required: result.mfa_required,
        mfa_type: result.mfa_type,
    })
}

async fn store<S: SyncStrategy>(
    state: &AppState,
    template: &SyncTemplate<S>,
    member_id: i64,
    sign_in: SignIn,
    plain_state: String,
    credentials: Option<String>,
) -> AppResult<SidecarSession> {
    template
        .replace_and_queue(state, member_id, sign_in, plain_state, false, |session| {
            session.encrypted_credentials = credentials;
            Ok(())
        })
        .await
}

/// POST /complete with `timeout`, then the session stored and queued. `body` holds the `processId`
/// the sidecar gave to `initiate`.
pub async fn complete<S: SyncStrategy>(
    state: &AppState,
    client: &SidecarClient,
    template: &SyncTemplate<S>,
    login: &Login,
    timeout: Duration,
    body: &Value,
    member_id: i64,
) -> AppResult<SidecarSession> {
    complete_with(
        state, client, template, login, timeout, body, member_id, None,
    )
    .await
}

/// As `complete`, storing `credentials` (encrypted) with the session.
#[allow(clippy::too_many_arguments)]
pub async fn complete_with<S: SyncStrategy>(
    state: &AppState,
    client: &SidecarClient,
    template: &SyncTemplate<S>,
    login: &Login,
    timeout: Duration,
    body: &Value,
    member_id: i64,
    credentials: Option<String>,
) -> AppResult<SidecarSession> {
    let process_id = body["processId"].as_str().unwrap_or_default();
    let sign_in = template.resume_sign_in(state, member_id, process_id);
    let response: SidecarSessionState = client
        .post(
            "/complete",
            body,
            timeout,
            login.complete_message,
            login.complete_failure,
        )
        .await?;
    let session = non_blank(response.session_state, login.no_session)?;
    store(state, template, member_id, sign_in, session, credentials).await
}

pub fn non_blank(value: Option<String>, message: &str) -> AppResult<String> {
    Ok(value
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| error(SidecarErrorCode::InvalidData, message))?)
}
