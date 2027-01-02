//! La Première Brique's portfolio read over plain HTTP, for Picsou Desktop, which ships no
//! browser. The member signs in on LPB's own page in a native window
//! (`desktop/src-tauri/src/webview_bank/premiere_brique.rs`): only that form carries a reCAPTCHA.
//! The pages behind it answer the session's cookies alone.
//!
//! [`Reader::portfolio`] answers what `/portfolio` of `services/premiere-brique-auth` does: the
//! wallet balance from the dashboard, then the two exports. LPB answers an export request at
//! once, builds the file and pushes its short-lived link over ActionCable ([`cable`]); the file
//! is downloaded without the cookies and read by [`export`].
//!
//! Session cookies, export links and amounts are never logged.

mod cable;
mod export;
mod page;

use std::sync::Arc;
use std::time::Duration;

use chrono_tz::Tz;
use http::{HeaderMap, HeaderValue, StatusCode, header};
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use self::cable::{Export, Listener};
use self::export::{
    ExportError, Instalment, Loan, PendingSubscription, Portfolio, WalletOperation,
};
use self::page::Page;
use super::NativeSidecarError;
use super::common::{
    MemoryCookieJar, ReadBodyError, build_http_client, read_capped_bytes, read_capped_text,
    same_origin_url,
};
use crate::clock::{Clock, SystemClock};

/// LPB's own calendar, for the instalments due and the wallet's times.
const PARIS: Tz = chrono_tz::Europe::Paris;

pub const APP_URL: &str = "https://app.lapremierebrique.fr";
/// The bucket LPB's export links point to.
const EXPORT_URL: &str = "https://la-premiere-brique-production.s3.eu-west-1.amazonaws.com";
const EXPORT_PATH_PREFIX: &str = "/store/export/";

const DASHBOARD_PATH: &str = "/?locale=fr";
const INVESTMENTS_PATH: &str = "/fr/investissements";
const INVESTMENTS_EXPORT_PATH: &str = "/fr/investissements/exports";
const WALLET_PATH: &str = "/fr/mon-compte/portefeuille";
const WALLET_EXPORT_PATH: &str = "/fr/mon-compte/portefeuille/exports";

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_EXPORT_BYTES: usize = 10 * 1024 * 1024;

/// LPB rounds each withholding line to the cent: hundreds of them may sum a few cents away from
/// the balance.
const WALLET_TOLERANCE: Decimal = Decimal::from_parts(5, 0, 0, false, 2);

/// The errors a cookie renewal may come with (`sidecar::cookie_renewal`).
const RENEWABLE: [&str; 6] = [
    "UPSTREAM_UNAVAILABLE",
    "UPSTREAM_FORMAT_CHANGED",
    "PORTFOLIO_INCOMPLETE",
    "RATE_LIMITED",
    "INVALID_DATA",
    "INTERNAL_ERROR",
];

fn unavailable() -> NativeSidecarError {
    NativeSidecarError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE")
}

fn format_changed() -> NativeSidecarError {
    NativeSidecarError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_FORMAT_CHANGED")
}

fn expired() -> NativeSidecarError {
    NativeSidecarError::new(StatusCode::UNAUTHORIZED, "SESSION_EXPIRED")
}

impl From<ExportError> for NativeSidecarError {
    fn from(error: ExportError) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, error.code())
    }
}

/// Where and how long to read: LPB itself, or a test's server.
#[derive(Debug, Clone)]
pub struct Settings {
    pub app_url: String,
    pub export_url: String,
    pub clock: Arc<dyn Clock>,
    /// How long LPB may take to confirm that it will push the export.
    pub subscribe_timeout: Duration,
    /// How long it may take to build one.
    pub export_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            app_url: APP_URL.to_owned(),
            export_url: EXPORT_URL.to_owned(),
            clock: Arc::new(SystemClock),
            subscribe_timeout: Duration::from_secs(15),
            export_timeout: Duration::from_secs(90),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Reader {
    app: Url,
    export: Url,
    settings: Settings,
}

impl Default for Reader {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

/// The answer to `/portfolio`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    currency: &'static str,
    loans: Vec<Loan>,
    loans_total_eur: Decimal,
    instalments: Vec<Instalment>,
    wallet_eur: Decimal,
    /// None when the wallet export could not be read, or held nothing: the loans and the balance
    /// still are.
    wallet_operations: Option<Vec<WalletOperation>>,
    wallet_operations_total_eur: Option<Decimal>,
    wallet_reconciled: Option<bool>,
    pending_subscriptions: Option<Vec<PendingSubscription>>,
    snapshot_complete: bool,
    session_state: String,
}

impl Reader {
    pub fn new(settings: Settings) -> Self {
        Self {
            app: Url::parse(&settings.app_url).expect("a valid app URL"),
            export: Url::parse(&settings.export_url).expect("a valid export URL"),
            settings,
        }
    }

    /// The session LPB answers with when it takes these cookies for a signed-in member's:
    /// `SESSION_EXPIRED` when it asks for a sign-in, `UPSTREAM_FORMAT_CHANGED` when its page shows
    /// no balance (a page open to anyone, which no import could read).
    pub async fn confirm_session(&self, session_state: &str) -> Result<String, NativeSidecarError> {
        let session = self.open(session_state)?;
        session.wallet_balance().await?;
        Ok(session.jar.serialize_json())
    }

    /// Every loan and the wallet, with the refreshed session. When only the exports fail, the
    /// answer is the renewed session and the reason, never an empty portfolio.
    pub async fn portfolio(&self, session_state: &str) -> Result<Value, NativeSidecarError> {
        let session = self.open(session_state)?;
        let wallet = session.wallet_balance().await?;
        // A readable balance proves the session before either export can fail.
        let renewal = renewed_state(session_state, &session.jar);
        let error = match session.snapshot(wallet).await {
            Ok(snapshot) => {
                return serde_json::to_value(snapshot).map_err(|_| {
                    NativeSidecarError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR")
                });
            }
            Err(error) => error,
        };
        tracing::warn!("La Première Brique read failed (code={})", error.detail);
        match renewal {
            Some(state) if RENEWABLE.contains(&error.detail.as_str()) => {
                Ok(json!({ "sessionState": state, "collectionError": error.detail }))
            }
            _ => Err(error),
        }
    }

    fn open(&self, session_state: &str) -> Result<Session<'_>, NativeSidecarError> {
        let jar = MemoryCookieJar::new();
        jar.restore_json(session_state, "INVALID_SESSION_STATE")?;
        let http = build_http_client(
            jar.clone(),
            USER_AGENT,
            REQUEST_TIMEOUT,
            &[("accept-language", "fr-FR,fr;q=0.9")],
        )?;
        Ok(Session {
            reader: self,
            jar,
            http,
        })
    }

    /// An export link LPB pushed, checked: its bucket, its folder, a workbook.
    fn export_link(&self, link: &str) -> Option<Url> {
        let url = Url::parse(link).ok()?;
        let same_origin = url.origin() == self.export.origin();
        (same_origin
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with(EXPORT_PATH_PREFIX)
            && url.path().ends_with(".xlsx"))
        .then_some(url)
    }
}

/// One of LPB's two exports.
#[derive(Clone, Copy)]
enum Request {
    /// A link the page's script sends.
    Investments,
    /// A form.
    Wallet,
}

/// One read, signed in with the member's cookies.
struct Session<'a> {
    reader: &'a Reader,
    jar: Arc<MemoryCookieJar>,
    http: reqwest::Client,
}

impl Session<'_> {
    /// A page of the app, redirects within it followed.
    async fn page(&self, path: &str) -> Result<Page, NativeSidecarError> {
        let app = &self.reader.app;
        let mut url = app.join(path).map_err(|_| unavailable())?;
        for _ in 0..=MAX_REDIRECTS {
            let response = self
                .http
                .get(url.clone())
                .header(header::ACCEPT, "text/html,application/xhtml+xml")
                .send()
                .await
                .map_err(|e| NativeSidecarError::request_failed(&e))?;
            if let Some(next) = checked(app, &url, &response)? {
                url = next;
                continue;
            }
            return read_capped_text(response, MAX_PAGE_BYTES)
                .await
                .map(|html| Page::new(&html))
                .map_err(body_failed);
        }
        Err(format_changed())
    }

    async fn wallet_balance(&self) -> Result<Decimal, NativeSidecarError> {
        let dashboard = self.page(DASHBOARD_PATH).await?;
        let link = dashboard.wallet_link().ok_or_else(format_changed)?;
        Ok(export::parse_wallet_balance(&link)?)
    }

    async fn snapshot(&self, wallet_eur: Decimal) -> Result<Snapshot, NativeSidecarError> {
        let (file, profile_id) = self.export(Request::Investments, None).await?;
        let portfolio = match &file {
            Some(bytes) => {
                let today = self.reader.settings.clock.now().with_timezone(&PARIS);
                export::parse_portfolio(bytes, today.date_naive())?
            }
            None => Portfolio::default(),
        };
        let operations = self.wallet_operations(&profile_id).await?;
        let total = operations.as_ref().map(|operations| {
            let done = operations.iter().filter(|op| op.succeeded);
            done.map(|op| op.amount_eur).sum::<Decimal>()
        });
        let reconciled = total.map(|total| (total - wallet_eur).abs() <= WALLET_TOLERANCE);
        if file.is_none() && !(reconciled == Some(true) && never_repaid(operations.as_deref())) {
            tracing::warn!("La Première Brique exported no loan to a member who may have some");
            return Err(ExportError::Incomplete.into());
        }
        // No operation at all: a new member, or a wrong answer. Sent as an export not read, which
        // changes nothing for the first and keeps the second's subscriptions (even a cancelled one
        // leaves its operations, so they never go this way).
        let operations = operations.filter(|operations| !operations.is_empty());
        let known = operations.is_some();
        Ok(Snapshot {
            currency: "EUR",
            loans_total_eur: portfolio.loans.iter().map(|loan| loan.value_eur).sum(),
            wallet_eur,
            pending_subscriptions: operations
                .as_ref()
                .map(|operations| export::pending_subscriptions(&portfolio.loans, operations)),
            wallet_reconciled: reconciled.filter(|_| known),
            wallet_operations_total_eur: total.filter(|_| known),
            snapshot_complete: known,
            wallet_operations: operations,
            loans: portfolio.loans,
            instalments: portfolio.instalments,
            session_state: self.jar.serialize_json(),
        })
    }

    /// Every wallet operation, or None when its export fails: the loans are read already. An
    /// expired session still fails the whole read.
    async fn wallet_operations(
        &self,
        profile_id: &str,
    ) -> Result<Option<Vec<WalletOperation>>, NativeSidecarError> {
        let read = match self.export(Request::Wallet, Some(profile_id)).await {
            Ok((Some(bytes), _)) => export::parse_wallet(&bytes).map_err(NativeSidecarError::from),
            Ok((None, _)) => Ok(Vec::new()),
            Err(error) => Err(error),
        };
        match read {
            Ok(operations) => Ok(Some(operations)),
            Err(error) if error.detail == "SESSION_EXPIRED" => Err(error),
            Err(error) => {
                tracing::warn!(
                    "La Première Brique wallet export unavailable (code={})",
                    error.detail
                );
                Ok(None)
            }
        }
    }

    /// Asks for an export and downloads it: the file, None when LPB has nothing to export, and
    /// the member's id its page gave (`known_profile` when that page gives none).
    async fn export(
        &self,
        request: Request,
        known_profile: Option<&str>,
    ) -> Result<(Option<Vec<u8>>, String), NativeSidecarError> {
        let (page_path, path) = match request {
            Request::Investments => (INVESTMENTS_PATH, INVESTMENTS_EXPORT_PATH),
            Request::Wallet => (WALLET_PATH, WALLET_EXPORT_PATH),
        };
        let page = self.page(page_path).await?;
        let token = page.csrf_token().ok_or_else(format_changed)?;
        let profile_id = page
            .profile_id()
            .or_else(|| known_profile.map(str::to_owned))
            .ok_or_else(format_changed)?;
        let fields = match request {
            Request::Investments => Vec::new(),
            Request::Wallet => page.form_fields(path).ok_or_else(format_changed)?,
        };
        let listener = self.listen(&profile_id).await?;
        self.ask(page_path, path, &token, &fields).await?;
        let file = match listener.export(self.reader.settings.export_timeout).await? {
            Export::Ready(link) => Some(self.download(&link).await?),
            Export::Empty => None,
        };
        Ok((file, profile_id))
    }

    async fn listen(&self, profile_id: &str) -> Result<Listener, NativeSidecarError> {
        let cable = self.reader.app.join("/cable").map_err(|_| unavailable())?;
        let timeout = self.reader.settings.subscribe_timeout;
        Listener::subscribe(&self.http, &cable, profile_id, timeout).await
    }

    /// The request the page itself sends when the member asks for the export.
    async fn ask(
        &self,
        page_path: &str,
        path: &str,
        token: &str,
        fields: &[(String, String)],
    ) -> Result<(), NativeSidecarError> {
        let app = &self.reader.app;
        let url = app.join(path).map_err(|_| unavailable())?;
        let referer = app.join(page_path).map_err(|_| unavailable())?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-csrf-token",
            HeaderValue::from_str(token).map_err(|_| format_changed())?,
        );
        for (name, value) in [
            (header::ORIGIN, app.origin().ascii_serialization()),
            (header::REFERER, referer.to_string()),
        ] {
            headers.insert(
                name,
                HeaderValue::from_str(&value).map_err(|_| unavailable())?,
            );
        }
        let response = self
            .http
            .post(url.clone())
            .headers(headers)
            .header("x-requested-with", "XMLHttpRequest")
            .header(
                header::ACCEPT,
                "text/vnd.turbo-stream.html, text/javascript, text/html;q=0.9, */*;q=0.5",
            )
            .form(fields)
            .send()
            .await
            .map_err(|e| NativeSidecarError::request_failed(&e))?;
        // Accepted either way: LPB answers 204, or sends the form's page elsewhere in the app.
        checked(app, &url, &response).map(|_| ())
    }

    /// The signed link needs no cookie: it is fetched without any, and without redirects.
    async fn download(&self, link: &str) -> Result<Vec<u8>, NativeSidecarError> {
        let url = self.reader.export_link(link).ok_or_else(|| {
            tracing::warn!("La Première Brique pushed an export link outside its bucket");
            format_changed()
        })?;
        let http = build_http_client(MemoryCookieJar::new(), USER_AGENT, REQUEST_TIMEOUT, &[])?;
        let response = http
            .get(url)
            .send()
            .await
            .map_err(|e| NativeSidecarError::request_failed(&e))?;
        if response.status() != StatusCode::OK {
            tracing::warn!(
                "La Première Brique export download failed (status={})",
                response.status().as_u16()
            );
            return Err(unavailable());
        }
        read_capped_bytes(response, MAX_EXPORT_BYTES)
            .await
            .map_err(body_failed)
    }
}

/// Whether no loan ever paid into the wallet. An empty portfolio export is believed only next to
/// such a wallet, whose operations also add up to its balance: the export keeps repaid loans. The
/// connector refuses it too for a member whose loans it holds; this one is for the first import,
/// which has nothing to compare with.
fn never_repaid(operations: Option<&[WalletOperation]>) -> bool {
    operations.is_some_and(|operations| {
        !operations
            .iter()
            .any(|op| op.succeeded && op.kind == "REPAYMENT")
    })
}

fn body_failed(error: ReadBodyError) -> NativeSidecarError {
    match error {
        ReadBodyError::Transport(e) => NativeSidecarError::request_failed(&e),
        ReadBodyError::TooLarge { .. } => format_changed(),
    }
}

/// The page a response redirects to, None when it is the answer; an error for anything else: the
/// sign-in page, Cloudflare's challenge, a refusal.
fn checked(
    app: &Url,
    current: &Url,
    response: &reqwest::Response,
) -> Result<Option<Url>, NativeSidecarError> {
    let status = response.status();
    if status.is_redirection() {
        let next = response
            .headers()
            .get(header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(|location| same_origin_url(app, current, location))
            .ok_or_else(format_changed)?;
        if is_sign_in(&next) {
            return Err(expired());
        }
        return Ok(Some(next));
    }
    if status.is_success() {
        return Ok(None);
    }
    tracing::warn!(
        "La Première Brique answered with status {}",
        status.as_u16()
    );
    let challenged = response
        .headers()
        .get("cf-mitigated")
        .is_some_and(|value| value == "challenge");
    Err(match status {
        StatusCode::FORBIDDEN | StatusCode::SERVICE_UNAVAILABLE if challenged => {
            NativeSidecarError::new(StatusCode::FORBIDDEN, "CAPTCHA_BLOCKED")
        }
        // Devise answers a script's request this way rather than with a redirect.
        StatusCode::UNAUTHORIZED => expired(),
        StatusCode::TOO_MANY_REQUESTS => {
            NativeSidecarError::new(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")
        }
        _ if status.is_server_error() => {
            NativeSidecarError::unavailable(status, response.headers())
        }
        _ => format_changed(),
    })
}

/// LPB's sign-in page, with or without its locale.
pub fn is_sign_in(url: &Url) -> bool {
    url.path().trim_end_matches('/').ends_with("/users/sign_in")
}

/// The stored session with the values LPB renewed, None when it renewed none or dropped a cookie
/// (a sign-out). The cookies keep their order and every other field, as the backend checks.
fn renewed_state(session_state: &str, jar: &MemoryCookieJar) -> Option<String> {
    let current = jar.snapshot();
    let mut state: Value = serde_json::from_str(session_state).ok()?;
    let mut changed = false;
    for cookie in state.get_mut("cookies")?.as_array_mut()? {
        let field = |name: &str| cookie.get(name).and_then(Value::as_str).unwrap_or("");
        let domain = field("domain").trim_start_matches('.').to_ascii_lowercase();
        let path = Some(field("path")).filter(|p| !p.is_empty()).unwrap_or("/");
        let value = current
            .iter()
            .find(|c| c.name == field("name") && c.domain == domain && c.path == path)
            .map(|c| c.value.clone())
            .filter(|value| !value.trim().is_empty())?;
        if field("value") != value {
            changed = true;
            cookie["value"] = Value::from(value);
        }
    }
    changed.then(|| state.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_workbook_of_lpb_s_export_folder_is_downloaded() {
        let reader = Reader::default();
        let origin = EXPORT_URL.trim_end_matches('/');
        let link = format!("{origin}/store/export/portfolio.xlsx?signature=s");
        assert!(reader.export_link(&link).is_some());
        let with_login = link.replace("https://", "https://user:secret@");
        for refused in [
            format!("{origin}/other/portfolio.xlsx"),
            format!("{origin}/store/export/../../other/portfolio.xlsx"),
            format!("{origin}/store/export/portfolio.html"),
            link.replace("https://", "http://"),
            with_login,
            "https://files.example.com/store/export/portfolio.xlsx".to_owned(),
            "not a link".to_owned(),
        ] {
            assert!(reader.export_link(&refused).is_none(), "{refused}");
        }
    }
}
