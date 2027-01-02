//! La Première Brique (LPB) sign-in in a native window.
//!
//! The member signs in on LPB's own page: only its form carries a reCAPTCHA, and Picsou never
//! sees the e-mail or the password. The pages behind it need the session's cookies alone, so the
//! window closes as soon as `picsou::native_sidecars::premiere_brique` confirms them, and the same
//! reader then fetches the portfolio over plain HTTP for every sync.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::StatusCode;
use picsou::native_sidecars::NativeSidecarError;
use picsou::native_sidecars::premiere_brique::Reader;
use serde_json::{Value, json};
use tauri::{
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tokio::time::Instant;
use uuid::Uuid;

use super::bnp::{ApiError, WebviewStartResponse, WebviewStatusResponse};
use super::{
    check_navigation_scheme, document_ready_complete, enforce_main_frame_url,
    is_allowed_main_frame_url, is_domain_or_subdomain,
};

const BANK: &str = "LPB";
const DOMAIN: &str = "lapremierebrique.fr";
const APP_HOST: &str = "app.lapremierebrique.fr";
const LOGIN_URL: &str = "https://app.lapremierebrique.fr/fr/users/sign_in";
const WINDOW_TITLE: &str = "Connexion — La Première Brique";

const LOGIN_TTL: Duration = Duration::from_secs(300);
/// How long a session waits for the backend, which polls every few seconds.
const DONE_TTL: Duration = Duration::from_secs(180);
const POLL_INTERVAL: Duration = Duration::from_millis(600);
/// How long before the page the member stays on is checked again.
const RECHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How long the window may show no page at all before LPB is taken for unreachable.
const BLANK_TTL: Duration = Duration::from_secs(3);

/// Prepares LPB's sign-in page, each time it is shown:
/// - "Se souvenir de moi" is ticked, or LPB would end the session within hours and every sync
///   would ask the member to sign in again. The box stays theirs to untick: a refused password or
///   the way back brings another form (Turbo clones the pages it leaves, without their
///   listeners), so their choice is kept for the window's life.
/// - The Google, Apple and LinkedIn buttons are hidden: those providers refuse to sign in inside
///   an app's window. `navigation_allowed` blocks them too.
///
/// Set through the CSSOM: LPB's content security policy may refuse a style element.
const PREPARE_PAGE_JS: &str = r#"(function () {
  if (location.hostname !== "app.lapremierebrique.fr") return;
  var FORGET = "picsou-forget-me";
  var REMEMBER = 'input[type="checkbox"][name="user[remember_me]"]';
  function prepare() {
    document.querySelectorAll(REMEMBER).forEach(function (box) {
      box.checked = !sessionStorage.getItem(FORGET);
    });
    document.querySelectorAll('a[href*="/users/auth/"], form[action*="/users/auth/"]').forEach(function (el) {
      el.style.setProperty("display", "none", "important");
    });
  }
  document.addEventListener("change", function (event) {
    if (!event.target.matches(REMEMBER)) return;
    if (event.target.checked) sessionStorage.removeItem(FORGET);
    else sessionStorage.setItem(FORGET, "1");
  });
  ["DOMContentLoaded", "turbo:load", "turbo:render"].forEach(function (event) {
    document.addEventListener(event, prepare);
  });
})();"#;

#[derive(Debug, Clone)]
enum Status {
    Waiting,
    Done { session_state: String, at: Instant },
    Cancelled,
    Failed(String),
}

struct Process {
    status: Status,
    window_label: String,
    created_at: Instant,
}

pub struct PremiereBriqueWebviewManager {
    processes: Mutex<HashMap<String, Process>>,
    reader: Reader,
}

impl PremiereBriqueWebviewManager {
    pub fn new() -> Self {
        Self {
            processes: Mutex::default(),
            reader: Reader::default(),
        }
    }

    fn processes(&self) -> MutexGuard<'_, HashMap<String, Process>> {
        self.processes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Opens the sign-in window, closing the one an earlier attempt left open.
    pub async fn start_login(
        self: &Arc<Self>,
        app: AppHandle,
    ) -> Result<WebviewStartResponse, ApiError> {
        let internal = || ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR");
        self.close_all(&app);
        let process_id = Uuid::new_v4().simple().to_string();
        let window_label = format!("picsou-premiere-brique-{process_id}");
        let login_url = Url::parse(LOGIN_URL).map_err(|_| internal())?;
        self.insert(&process_id, &window_label);

        let (manager, pid) = (Arc::clone(self), process_id.clone());
        let window = tokio::task::spawn_blocking(move || {
            let (on_load, load_pid) = (Arc::clone(&manager), pid.clone());
            let back_to = login_url.clone();
            let window =
                WebviewWindowBuilder::new(&app, &window_label, WebviewUrl::External(login_url))
                    .title(WINDOW_TITLE)
                    .inner_size(1040.0, 780.0)
                    .min_inner_size(720.0, 560.0)
                    .center()
                    .incognito(true)
                    .visible(true)
                    .focused(true)
                    .initialization_script(PREPARE_PAGE_JS)
                    .on_navigation(navigation_allowed)
                    .on_page_load(move |window, payload| {
                        enforce_main_frame_url(
                            BANK,
                            &window,
                            payload.url(),
                            &back_to,
                            |url| is_allowed_main_frame_url(url, &[DOMAIN]),
                            || {
                                on_load.end(
                                    &load_pid,
                                    Status::Failed("UPSTREAM_UNAVAILABLE".to_owned()),
                                );
                            },
                        );
                    })
                    .build()?;
            window.on_window_event(move |event| {
                if matches!(
                    event,
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                ) {
                    manager.end(&pid, Status::Cancelled);
                }
            });
            Ok::<WebviewWindow, tauri::Error>(window)
        })
        .await
        .map_err(|_| internal())?
        .map_err(|_| {
            self.processes().remove(&process_id);
            ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE")
        })?;
        tracing::info!("La Première Brique sign-in window opened");

        let (manager, pid) = (Arc::clone(self), process_id.clone());
        tokio::spawn(async move { manager.watch(&pid, window).await });
        Ok(WebviewStartResponse {
            process_id,
            status: "WAITING_LOGIN",
        })
    }

    fn insert(&self, process_id: &str, window_label: &str) {
        self.processes().insert(
            process_id.to_owned(),
            Process {
                status: Status::Waiting,
                window_label: window_label.to_owned(),
                created_at: Instant::now(),
            },
        );
    }

    /// The state of an attempt. Its session is given once, then forgotten.
    pub fn get_status(&self, process_id: &str) -> Result<WebviewStatusResponse, ApiError> {
        let gone = || ApiError::new(StatusCode::GONE, "SESSION_EXPIRED");
        let mut processes = self.processes();
        let process = processes.get(process_id).ok_or_else(gone)?;
        if matches!(process.status, Status::Waiting) {
            return Ok(answer("WAITING_LOGIN"));
        }
        let ended = processes.remove(process_id).ok_or_else(gone)?;
        match ended.status {
            Status::Done { at, .. } if at.elapsed() >= DONE_TTL => Err(gone()),
            Status::Done { session_state, .. } => Ok(WebviewStatusResponse {
                session_state: Some(session_state),
                ..answer("DONE")
            }),
            Status::Failed(code) => Ok(WebviewStatusResponse {
                error_code: Some(code),
                ..answer("FAILED")
            }),
            Status::Waiting | Status::Cancelled => Ok(answer("CANCELLED")),
        }
    }

    pub fn cancel(&self, app: &AppHandle, process_id: &str) -> bool {
        let removed = self.processes().remove(process_id);
        removed.is_some_and(|process| {
            destroy(app, &process.window_label);
            true
        })
    }

    /// Closes every window; the backend is told their attempts expired.
    pub fn close_all(&self, app: &AppHandle) {
        let open: Vec<Process> = self.processes().drain().map(|(_, p)| p).collect();
        for process in open {
            destroy(app, &process.window_label);
        }
    }

    /// The portfolio as `/portfolio` of the Docker sidecar answers it.
    pub async fn portfolio(&self, session_state: &str) -> Result<Value, NativeSidecarError> {
        self.reader.portfolio(session_state).await
    }

    /// Ends an attempt still waiting for the member; whether it was.
    fn end(&self, process_id: &str, status: Status) -> bool {
        let mut processes = self.processes();
        let waiting = processes
            .get_mut(process_id)
            .filter(|p| matches!(p.status, Status::Waiting));
        waiting.is_some_and(|process| {
            process.status = status;
            true
        })
    }

    fn is_waiting(&self, process_id: &str) -> bool {
        self.processes()
            .get(process_id)
            .is_some_and(|p| matches!(p.status, Status::Waiting))
    }

    /// Follows the window until LPB takes its cookies for a signed-in member's.
    async fn watch(self: Arc<Self>, process_id: &str, window: impl SignInWindow) {
        // The last page LPB did not serve to a signed-in member, when it was checked and why.
        let mut refused: Option<(Url, Instant, String)> = None;
        let mut blank_since: Option<Instant> = None;
        while self.is_waiting(process_id) {
            if self.expired(process_id) {
                tracing::warn!("La Première Brique sign-in window timed out");
                let reason = refused.map(|(_, _, code)| code);
                let code = reason.unwrap_or_else(|| "SESSION_EXPIRED".to_owned());
                self.end(process_id, Status::Failed(code));
                break;
            }
            let url = match window.page() {
                Shown::Page(url) => url,
                Shown::Nothing => {
                    if blank_since.get_or_insert_with(Instant::now).elapsed() >= BLANK_TTL {
                        tracing::warn!("La Première Brique sign-in page could not be loaded");
                        self.end(
                            process_id,
                            Status::Failed("UPSTREAM_UNAVAILABLE".to_owned()),
                        );
                        break;
                    }
                    tokio::time::sleep(POLL_INTERVAL).await;
                    continue;
                }
                Shown::Closed => {
                    self.end(process_id, Status::Cancelled);
                    break;
                }
            };
            blank_since = None;
            let checked_lately = refused
                .as_ref()
                .is_some_and(|(page, at, _)| *page == url && at.elapsed() < RECHECK_INTERVAL);
            if !may_be_signed_in(&url) {
                refused = None;
            } else if !checked_lately && window.is_ready().await {
                match window.session(&self.reader).await {
                    Ok(session_state) => {
                        self.finish(process_id, session_state);
                        break;
                    }
                    // One of LPB's public pages, or a member signed in whose cookies are not in
                    // the window's store yet, or a request that failed, or a dashboard without
                    // the member's balance: none of them is worth the sign-in the member may just
                    // have finished, or be about to.
                    Err(error)
                        if matches!(
                            error.detail.as_str(),
                            "SESSION_EXPIRED" | "UPSTREAM_UNAVAILABLE" | "UPSTREAM_FORMAT_CHANGED"
                        ) =>
                    {
                        refused = Some((url, Instant::now(), error.detail));
                    }
                    Err(error) => {
                        tracing::warn!(
                            "La Première Brique session check failed (code={})",
                            error.detail
                        );
                        self.end(process_id, Status::Failed(error.detail));
                        break;
                    }
                }
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        window.close();
    }

    fn expired(&self, process_id: &str) -> bool {
        self.processes()
            .get(process_id)
            .is_none_or(|p| p.created_at.elapsed() >= LOGIN_TTL)
    }

    /// Hands the session to the backend's next poll, and drops it if none comes.
    fn finish(self: &Arc<Self>, process_id: &str, session_state: String) {
        let done = Status::Done {
            session_state,
            at: Instant::now(),
        };
        if !self.end(process_id, done) {
            return;
        }
        tracing::info!("La Première Brique signed in, closing the window");
        let (manager, pid) = (Arc::clone(self), process_id.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(DONE_TTL).await;
            manager.processes().remove(&pid);
        });
    }
}

/// What a window shows.
enum Shown {
    Page(Url),
    /// Open, without a page: its first one failed to load. Only macOS then gives no address;
    /// elsewhere the browser's own error page keeps the address that failed.
    Nothing,
    Closed,
}

/// What following a sign-in needs of its window.
trait SignInWindow: Send + Sync {
    fn page(&self) -> Shown;
    fn is_ready(&self) -> impl Future<Output = bool> + Send;
    /// Its cookies as a session LPB confirms, `SESSION_EXPIRED` when it does not.
    fn session(
        &self,
        reader: &Reader,
    ) -> impl Future<Output = Result<String, NativeSidecarError>> + Send;
    fn close(&self);
}

impl SignInWindow for WebviewWindow {
    fn page(&self) -> Shown {
        match self.url() {
            Ok(url) => Shown::Page(url),
            Err(_) if self.app_handle().get_webview_window(self.label()).is_some() => {
                Shown::Nothing
            }
            Err(_) => Shown::Closed,
        }
    }

    async fn is_ready(&self) -> bool {
        document_ready_complete(self).await
    }

    async fn session(&self, reader: &Reader) -> Result<String, NativeSidecarError> {
        let window = self.clone();
        // WebView2 answers from the main thread: asking from an async task could deadlock.
        let cookies = tokio::task::spawn_blocking(move || window.cookies())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let state = session_state(cookies.iter().map(|c| Cookie {
            name: c.name(),
            value: c.value(),
            domain: c.domain().unwrap_or(APP_HOST),
            path: c.path().unwrap_or("/"),
        }))
        .ok_or_else(|| NativeSidecarError::new(StatusCode::UNAUTHORIZED, "SESSION_EXPIRED"))?;
        reader.confirm_session(&state).await
    }

    fn close(&self) {
        let _ = self.destroy();
    }
}

fn answer(status: &'static str) -> WebviewStatusResponse {
    WebviewStatusResponse {
        status,
        session_state: None,
        error_code: None,
    }
}

fn destroy(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.destroy();
    }
}

/// Every frame's navigation, reCAPTCHA's included; the hosts are checked by the main frame only.
fn navigation_allowed(url: &Url) -> bool {
    let provider_sign_in = url.host_str() == Some(APP_HOST) && url.path().contains("/users/auth/");
    !provider_sign_in && check_navigation_scheme(BANK, url)
}

/// A page of the app past the account pages (sign-in, sign-up, forgotten password). Some are
/// public, so only [`Reader::confirm_session`] tells.
fn may_be_signed_in(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(APP_HOST)
        && !url.path().split('/').any(|part| part == "users")
}

struct Cookie<'a> {
    name: &'a str,
    value: &'a str,
    domain: &'a str,
    path: &'a str,
}

/// LPB's cookies in the shape the backend stores, None when the window holds none.
fn session_state<'a>(cookies: impl Iterator<Item = Cookie<'a>>) -> Option<String> {
    let kept: Vec<Value> = cookies
        .filter(|c| {
            let domain = c.domain.trim_start_matches('.').to_ascii_lowercase();
            is_domain_or_subdomain(&domain, DOMAIN) && !c.value.is_empty()
        })
        .map(|c| json!({ "name": c.name, "value": c.value, "domain": c.domain, "path": c.path }))
        .collect();
    (!kept.is_empty()).then(|| json!({ "cookies": kept }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    fn manager() -> Arc<PremiereBriqueWebviewManager> {
        Arc::new(PremiereBriqueWebviewManager::new())
    }

    #[test]
    fn only_the_app_past_its_account_pages_is_worth_a_check() {
        for page in [
            "https://app.lapremierebrique.fr/?locale=fr",
            "https://app.lapremierebrique.fr/fr/investissements",
            "https://app.lapremierebrique.fr/fr/projects",
        ] {
            assert!(may_be_signed_in(&url(page)), "{page}");
        }
        for page in [
            "about:blank",
            "https://app.lapremierebrique.fr/users/sign_in",
            "https://app.lapremierebrique.fr/fr/users/sign_in",
            "https://app.lapremierebrique.fr/fr/users/password/new",
            "https://www.lapremierebrique.fr/",
            "http://app.lapremierebrique.fr/",
        ] {
            assert!(!may_be_signed_in(&url(page)), "{page}");
        }
    }

    #[test]
    fn a_provider_sign_in_is_blocked_and_the_recaptcha_is_not() {
        for page in [
            "https://app.lapremierebrique.fr/users/auth/google_oauth2?locale=fr",
            "http://app.lapremierebrique.fr/",
        ] {
            assert!(!navigation_allowed(&url(page)), "{page}");
        }
        for page in [
            LOGIN_URL,
            "https://www.google.com/recaptcha/api2/anchor",
            "about:blank",
        ] {
            assert!(navigation_allowed(&url(page)), "{page}");
        }
    }

    #[test]
    fn the_session_keeps_lpb_s_cookies_only() {
        let cookie = |name, value, domain| Cookie {
            name,
            value,
            domain,
            path: "/",
        };
        let state = session_state(
            [
                cookie("_session", "s", "app.lapremierebrique.fr"),
                cookie("remember", "r", ".LaPremiereBrique.fr"),
                cookie("empty", "", "app.lapremierebrique.fr"),
                cookie("_GRECAPTCHA", "g", "www.google.com"),
                cookie("fake", "f", "notlapremierebrique.fr"),
            ]
            .into_iter(),
        )
        .unwrap();
        let state: Value = serde_json::from_str(&state).unwrap();
        let names: Vec<&str> = state["cookies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["_session", "remember"]);

        let none = session_state([cookie("_GRECAPTCHA", "g", "www.google.com")].into_iter());
        assert_eq!(none, None);
    }

    #[test]
    fn a_session_is_given_once() {
        let manager = manager();
        manager.insert("p", "w");
        assert_eq!(manager.get_status("p").unwrap().status, "WAITING_LOGIN");
        assert!(manager.end(
            "p",
            Status::Done {
                session_state: "state".to_owned(),
                at: Instant::now(),
            },
        ));

        let done = manager.get_status("p").unwrap();
        assert_eq!(done.status, "DONE");
        assert_eq!(done.session_state.as_deref(), Some("state"));
        let again = manager.get_status("p").unwrap_err();
        assert_eq!(
            (again.status, again.detail),
            (StatusCode::GONE, "SESSION_EXPIRED")
        );
    }

    const FORM: &str = LOGIN_URL;
    const HOME: &str = "https://app.lapremierebrique.fr/?locale=fr";

    /// No page at all, and a page still loading.
    const BLANK: &str = "";
    const LOADING: &str = "https://app.lapremierebrique.fr/?loading";
    const CLOSED: &str = "closed";

    /// A window whose member goes from page to page: each with the second it shows up, and the
    /// answers LPB gives to the checks, the last one repeated.
    struct Visit {
        opened: Instant,
        pages: Vec<(u64, &'static str)>,
        answers: Mutex<Vec<Result<&'static str, &'static str>>>,
        closed: Arc<Mutex<bool>>,
    }

    impl Visit {
        fn shown(&self) -> &'static str {
            let now = self.opened.elapsed().as_secs();
            let shown = self.pages.iter().rev().find(|(at, _)| *at <= now);
            shown.expect("a page from the start").1
        }
    }

    impl SignInWindow for Visit {
        fn page(&self) -> Shown {
            match self.shown() {
                BLANK => Shown::Nothing,
                CLOSED => Shown::Closed,
                page => Shown::Page(url(page)),
            }
        }

        async fn is_ready(&self) -> bool {
            self.shown() != LOADING
        }

        async fn session(&self, _: &Reader) -> Result<String, NativeSidecarError> {
            let mut answers = self.answers.lock().unwrap();
            let answer = if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers[0]
            };
            answer
                .map(str::to_owned)
                .map_err(|code| NativeSidecarError::new(StatusCode::BAD_GATEWAY, code))
        }

        fn close(&self) {
            *self.closed.lock().unwrap() = true;
        }
    }

    /// How an attempt ends and after how many seconds, its window closed.
    async fn follow(
        pages: Vec<(u64, &'static str)>,
        answers: Vec<Result<&'static str, &'static str>>,
    ) -> (WebviewStatusResponse, u64) {
        let (manager, opened) = (manager(), Instant::now());
        manager.insert("p", "w");
        let closed = Arc::default();
        let visit = Visit {
            opened,
            pages,
            answers: Mutex::new(answers),
            closed: Arc::clone(&closed),
        };
        Arc::clone(&manager).watch("p", visit).await;
        assert!(*closed.lock().unwrap(), "the window is left open");
        (manager.get_status("p").unwrap(), opened.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn the_window_closes_once_the_member_is_signed_in() {
        let (ended, after) = follow(vec![(0, FORM), (20, HOME)], vec![Ok("state")]).await;
        assert_eq!(ended.status, "DONE");
        assert_eq!(ended.session_state.as_deref(), Some("state"));
        assert!((20..25).contains(&after), "{after}");
    }

    /// The cookie store may lag behind the page, and the network fail for a moment: the member
    /// stays on the page they landed on, signed in.
    #[tokio::test(start_paused = true)]
    async fn a_check_that_fails_at_first_is_made_again_on_the_same_page() {
        for first in [
            "SESSION_EXPIRED",
            "UPSTREAM_UNAVAILABLE",
            "UPSTREAM_FORMAT_CHANGED",
        ] {
            let answers = vec![Err(first), Err(first), Ok("state")];
            let (ended, after) = follow(vec![(0, FORM), (20, HOME)], answers).await;
            assert_eq!(ended.status, "DONE", "{first}");
            assert!((20..40).contains(&after), "{after}");
        }
    }

    /// A new page is checked at once, however lately the one before was, and only when loaded.
    #[tokio::test(start_paused = true)]
    async fn a_new_page_is_checked_as_soon_as_it_is_loaded() {
        const PROJECTS: &str = "https://app.lapremierebrique.fr/fr/projects";
        let answers = || vec![Err("SESSION_EXPIRED"), Ok("state")];
        let (ended, after) = follow(vec![(0, PROJECTS), (2, HOME)], answers()).await;
        assert_eq!((ended.status, after), ("DONE", 2));
        let (ended, after) = follow(vec![(0, LOADING), (20, HOME)], vec![Ok("state")]).await;
        assert_eq!((ended.status, after), ("DONE", 20));
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_whose_page_cannot_be_loaded_says_lpb_is_unreachable() {
        let (ended, after) = follow(vec![(0, FORM), (1, BLANK)], vec![Ok("state")]).await;
        assert_eq!(ended.status, "FAILED");
        assert_eq!(ended.error_code.as_deref(), Some("UPSTREAM_UNAVAILABLE"));
        assert!((4..6).contains(&after), "{after}");

        // Slow to start is not unreachable, however often it happens, and a window the member
        // closed is no failure.
        let slow = vec![(0, BLANK), (2, FORM), (10, BLANK), (12, HOME)];
        assert_eq!(follow(slow, vec![Ok("state")]).await.0.status, "DONE");
        let (ended, _) = follow(vec![(0, FORM), (1, CLOSED)], vec![Ok("state")]).await;
        assert_eq!(ended.status, "CANCELLED");
    }

    /// LPB down for the whole attempt is not told as a sign-in the member did not finish.
    #[tokio::test(start_paused = true)]
    async fn an_attempt_that_never_reached_lpb_says_so() {
        let (ended, after) = follow(vec![(0, HOME)], vec![Err("UPSTREAM_UNAVAILABLE")]).await;
        assert_eq!(ended.error_code.as_deref(), Some("UPSTREAM_UNAVAILABLE"));
        assert!((300..310).contains(&after), "{after}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_lpb_will_not_take_back_ends_the_attempt() {
        for code in ["CAPTCHA_BLOCKED", "RATE_LIMITED"] {
            let (ended, after) = follow(vec![(0, HOME)], vec![Err(code)]).await;
            assert_eq!(ended.status, "FAILED");
            assert_eq!(ended.error_code.as_deref(), Some(code));
            assert!(after < 5, "{after}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_left_alone_closes_after_five_minutes() {
        for page in [FORM, "https://app.lapremierebrique.fr/fr/projects"] {
            let (ended, after) = follow(vec![(0, page)], vec![Err("SESSION_EXPIRED")]).await;
            assert_eq!(ended.status, "FAILED", "{page}");
            assert_eq!(ended.error_code.as_deref(), Some("SESSION_EXPIRED"));
            assert!((300..310).contains(&after), "{after}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_nobody_asks_for_is_forgotten() {
        let manager = manager();
        manager.insert("p", "w");
        manager.finish("p", "state".to_owned());
        tokio::time::sleep(DONE_TTL + Duration::from_secs(1)).await;
        assert_eq!(
            manager.get_status("p").unwrap_err().status,
            StatusCode::GONE
        );
        assert!(manager.processes().is_empty());
    }

    /// Closing the window the sign-in just ended also fires its close event.
    #[test]
    fn an_ended_attempt_keeps_how_it_ended() {
        let manager = manager();
        manager.insert("p", "w");
        assert!(manager.end("p", Status::Failed("RATE_LIMITED".to_owned())));
        assert!(!manager.end("p", Status::Cancelled));

        let failed = manager.get_status("p").unwrap();
        assert_eq!(failed.status, "FAILED");
        assert_eq!(failed.error_code.as_deref(), Some("RATE_LIMITED"));

        manager.insert("q", "w");
        assert!(manager.end("q", Status::Cancelled));
        assert_eq!(manager.get_status("q").unwrap().status, "CANCELLED");
    }
}
