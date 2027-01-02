//! The sign-in on Picsou Desktop: the member signs in on LPB's own page in a native window, and
//! the bridge that opened it (`desktop/src-tauri/src/webview_bank/premiere_brique.rs`) hands back
//! the session. Picsou never sees the e-mail or the password.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::sync::{self, BANK};
use crate::AppState;
use crate::connectors::sidecar::removals::SignIn;
use crate::connectors::sidecar::template::error;
use crate::connectors::sidecar::{SessionStatusResponse, SidecarHttp};
use crate::error::{AppError, AppResult};
use crate::ledger::sidecar::SidecarErrorCode;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The window closes by itself after 5 minutes.
const ATTEMPT_SECONDS: i64 = 360;

/// An open window: whose it is, until when, and what `store_session` needs to tell whether the
/// connection was removed since.
#[derive(Clone, Copy)]
struct Window {
    member_id: i64,
    deadline: DateTime<Utc>,
    sign_in: SignIn,
}

/// The open windows, by the bridge's process id.
#[derive(Default)]
struct Windows(Mutex<HashMap<String, Window>>);

impl Windows {
    fn map(&self) -> MutexGuard<'_, HashMap<String, Window>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owned(&self, process_id: &str, member_id: i64) -> Option<Window> {
        self.map()
            .get(process_id)
            .filter(|w| w.member_id == member_id)
            .copied()
    }

    fn remove(&self, process_id: &str) -> bool {
        self.map().remove(process_id).is_some()
    }
}

fn windows(state: &AppState) -> Arc<Windows> {
    state
        .connectors
        .jobs
        .local::<Windows>("premiere-brique-windows")
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartResponse {
    pub process_id: String,
    pub status: &'static str,
}

/// `WAITING_LOGIN`, `SYNCING` once the session is stored and its import queued, `CANCELLED` or
/// `FAILED`.
#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub status: &'static str,
    pub error_code: Option<SidecarErrorCode>,
    pub session: Option<SessionStatusResponse>,
}

impl StatusResponse {
    fn of(status: &'static str) -> Self {
        Self {
            status,
            error_code: None,
            session: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CancelResponse {
    pub cancelled: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BridgeAnswer {
    process_id: Option<String>,
    status: Option<String>,
    session_state: Option<String>,
    error_code: Option<String>,
}

pub fn supported(state: &AppState) -> bool {
    state.config.desktop.eq_ignore_ascii_case("true")
}

fn require_desktop(state: &AppState) -> AppResult<()> {
    if supported(state) {
        return Ok(());
    }
    Err(AppError::NotFound(
        "La Première Brique signs in through a window in Picsou Desktop only".to_owned(),
    ))
}

fn http(state: &AppState) -> SidecarHttp {
    SidecarHttp::new(state, BANK.service_name(), BANK.label())
}

pub async fn start(state: &AppState, member_id: i64) -> AppResult<StartResponse> {
    require_desktop(state)?;
    let sign_in = sync::sign_in(state, member_id);
    let started: BridgeAnswer = sync::client(state)
        .post(
            "/webview/start",
            &json!({}),
            CALL_TIMEOUT,
            "Could not open the La Première Brique sign-in window",
            None,
        )
        .await?;
    let process_id = started
        .process_id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            error(
                SidecarErrorCode::UpstreamFormatChanged,
                "The La Première Brique sign-in window has no identifier",
            )
        })?;
    let now = state.clock.now();
    let windows = windows(state);
    {
        let mut open = windows.map();
        open.retain(|_, w| w.deadline > now);
        open.insert(
            process_id.clone(),
            Window {
                member_id,
                deadline: now + chrono::Duration::seconds(ATTEMPT_SECONDS),
                sign_in,
            },
        );
    }
    // A connection removed while the window was opening did not find it in the map. Checked after
    // the insert, so that no removal falls in between.
    if let Err(removed) = sync::refuse_if_removed(state, sign_in, member_id) {
        windows.remove(&process_id);
        close(state, vec![process_id]).await;
        return Err(removed);
    }
    Ok(StartResponse {
        process_id,
        status: "WAITING_LOGIN",
    })
}

pub async fn status(
    state: &AppState,
    process_id: &str,
    member_id: i64,
) -> AppResult<StatusResponse> {
    require_desktop(state)?;
    let windows = windows(state);
    let window = windows
        .owned(process_id, member_id)
        .filter(|w| w.deadline > state.clock.now())
        .ok_or_else(|| {
            error(
                SidecarErrorCode::SessionExpired,
                "The La Première Brique sign-in expired",
            )
        })?;
    let what = "Could not read the La Première Brique sign-in window";
    let client = sync::client(state);
    let raw = http(state)
        .send::<()>(
            http::Method::GET,
            &format!("/webview/status/{process_id}"),
            None,
            CALL_TIMEOUT,
        )
        .await
        .map_err(|e| client.map_call_error(what, e))?;
    if !raw.is_success() {
        if matches!(
            raw.status,
            http::StatusCode::GONE | http::StatusCode::NOT_FOUND
        ) {
            windows.remove(process_id);
        }
        return Err(client.map_status(what, &raw, None).into());
    }
    let answer: BridgeAnswer = client.decode(what, &raw)?.unwrap_or_default();
    if answer.status.as_deref() == Some("WAITING_LOGIN") {
        return Ok(StatusResponse::of("WAITING_LOGIN"));
    }
    // Every other answer ends the attempt. One the member cancelled, or whose connection was
    // removed, while the bridge was answering is not theirs to finish any more.
    if !windows.remove(process_id) {
        return Ok(StatusResponse::of("CANCELLED"));
    }
    match answer.status.as_deref() {
        Some("CANCELLED") => Ok(StatusResponse::of("CANCELLED")),
        Some("FAILED") => Ok(StatusResponse {
            error_code: Some(
                BANK.parse(answer.error_code.as_deref())
                    .unwrap_or(SidecarErrorCode::UpstreamUnavailable),
            ),
            ..StatusResponse::of("FAILED")
        }),
        Some("DONE") => {
            let session =
                sync::store_session(state, window.sign_in, answer.session_state, member_id).await?;
            Ok(StatusResponse {
                session: Some(session),
                ..StatusResponse::of("SYNCING")
            })
        }
        _ => Err(error(
            SidecarErrorCode::UpstreamFormatChanged,
            "The La Première Brique sign-in window answered with an unexpected status",
        )
        .into()),
    }
}

pub async fn cancel(
    state: &AppState,
    process_id: &str,
    member_id: i64,
) -> AppResult<CancelResponse> {
    require_desktop(state)?;
    let windows = windows(state);
    if windows.owned(process_id, member_id).is_none() {
        return Ok(CancelResponse { cancelled: false });
    }
    windows.remove(process_id);
    close(state, vec![process_id.to_owned()]).await;
    Ok(CancelResponse { cancelled: true })
}

/// Forgets the member's windows once their connection is removed, and names them for [`close`].
pub fn forget_member(state: &AppState, member_id: i64) -> Vec<String> {
    windows(state)
        .map()
        .extract_if(|_, w| w.member_id == member_id)
        .map(|(process_id, _)| process_id)
        .collect()
}

/// Best effort: a window left open closes by itself, and its session is never stored.
pub async fn close(state: &AppState, process_ids: Vec<String>) {
    for process_id in process_ids {
        let path = format!("/webview/cancel/{process_id}");
        let _ = http(state)
            .send::<Value>(http::Method::POST, &path, Some(&json!({})), CALL_TIMEOUT)
            .await;
    }
}
