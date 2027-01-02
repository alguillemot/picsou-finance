//! The La Première Brique reader against a server that behaves as LPB's app does: pages behind a
//! session cookie, exports answered with 204 then pushed once, over ActionCable, to whoever
//! listens by then. Synthetic figures only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Form;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{TimeZone, Utc};
use picsou::clock::FixedClock;
use picsou::native_sidecars::premiere_brique::{Reader, Settings};
use rust_decimal::Decimal;
use rust_xlsxwriter::Workbook;
use serde_json::{Value, json};
use tokio::sync::broadcast;

const SESSION: &str = r#"{"cookies":[{"name":"_session","value":"first","domain":"127.0.0.1","path":"/","secure":true}]}"#;
const CSRF: &str = "csrf-token-1";
const PROFILE: u64 = 42;

/// What LPB does with an export request.
#[derive(Clone)]
enum Answer {
    File(Vec<u8>),
    Empty,
    Failed,
    /// A link that is not one of its export files.
    Link(&'static str),
    /// Nothing is ever pushed.
    Silent,
    Refused(StatusCode),
}

struct Lpb {
    investments: Answer,
    wallet: Answer,
    /// The wallet's balance on the dashboard.
    balance: Mutex<&'static str>,
    /// The dashboard shows no balance, as a page open to anyone.
    public: AtomicBool,
    /// The header and status of every page, instead of the page.
    challenge: bool,
    /// The status and header the export channel answers with, instead of opening.
    refusal: Mutex<Option<(StatusCode, &'static str, &'static str)>>,
    pushes: broadcast::Sender<Value>,
    /// What went wrong on the server's side: a request LPB would have refused.
    wrong: Mutex<Vec<String>>,
}

impl Lpb {
    fn expect(&self, holds: bool, what: &str) {
        if !holds {
            self.wrong.lock().unwrap().push(what.to_owned());
        }
    }

    fn push(&self, answer: &Answer, file: &str, origin: &str) -> Response {
        let message = match answer {
            Answer::File(_) => {
                json!({ "status": "success", "export_url": format!("{origin}/store/export/{file}.xlsx?signature=s") })
            }
            Answer::Link(link) => json!({ "status": "success", "export_url": link }),
            Answer::Empty => json!({ "status": "empty" }),
            Answer::Failed => json!({ "status": "error" }),
            Answer::Silent => return StatusCode::NO_CONTENT.into_response(),
            Answer::Refused(status) => return status.into_response(),
        };
        // As ActionCable: lost when nobody listens yet.
        let _ = self.pushes.send(message);
        StatusCode::NO_CONTENT.into_response()
    }
}

fn signed_in(headers: &HeaderMap) -> bool {
    headers
        .get(header::COOKIE)
        .and_then(|c| c.to_str().ok())
        .is_some_and(|c| c.contains("_session=first") || c.contains("_session=renewed"))
}

fn origin_of(headers: &HeaderMap) -> String {
    format!("http://{}", headers[header::HOST].to_str().unwrap())
}

async fn page(
    State(lpb): State<Arc<Lpb>>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    respond(&lpb, &path, &headers)
}

async fn dashboard(State(lpb): State<Arc<Lpb>>, headers: HeaderMap) -> Response {
    respond(&lpb, "", &headers)
}

fn respond(lpb: &Lpb, path: &str, headers: &HeaderMap) -> Response {
    if lpb.challenge {
        return (StatusCode::FORBIDDEN, [("cf-mitigated", "challenge")]).into_response();
    }
    if !signed_in(headers) {
        return (StatusCode::FOUND, [(header::LOCATION, "/fr/users/sign_in")]).into_response();
    }
    let balance = *lpb.balance.lock().unwrap();
    let dashboard = format!(
        r#"<a data-action="click->menu#open" href="/fr/mon-compte/portefeuille"><i></i>
           Solde <b>{balance}&nbsp;€</b></a>"#
    );
    let body = match path {
        "" if lpb.public.load(Ordering::Relaxed) => "<p>Bienvenue</p>",
        "" => dashboard.as_str(),
        "fr/investissements" => {
            r##"<a id="export-button" data-profile-id="42" data-remote="true" href="#">Export</a>"##
        }
        "fr/mon-compte/portefeuille" => {
            r#"<form action="/fr/mon-compte/portefeuille/exports" method="post">
               <input type="hidden" name="period" value="all"></form>"#
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let html = format!(r#"<html><meta name="csrf-token" content="{CSRF}">{body}</html>"#);
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::SET_COOKIE, "_session=renewed; path=/; HttpOnly"),
        ],
        html,
    )
        .into_response()
}

fn check_write(lpb: &Lpb, headers: &HeaderMap) {
    lpb.expect(
        signed_in(headers),
        "an export asked for without the session",
    );
    lpb.expect(
        headers.get("x-csrf-token").is_some_and(|t| t == CSRF),
        "an export asked for without the page's token",
    );
    lpb.expect(
        headers
            .get(header::ORIGIN)
            .is_some_and(|o| o.to_str().unwrap() == origin_of(headers)),
        "an export asked for from another origin",
    );
}

async fn export_investments(State(lpb): State<Arc<Lpb>>, headers: HeaderMap) -> Response {
    check_write(&lpb, &headers);
    lpb.push(&lpb.investments, "investments", &origin_of(&headers))
}

async fn export_wallet(
    State(lpb): State<Arc<Lpb>>,
    headers: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    check_write(&lpb, &headers);
    lpb.expect(
        fields == [("period".to_owned(), "all".to_owned())],
        "the wallet form sent without its fields",
    );
    lpb.push(&lpb.wallet, "wallet", &origin_of(&headers))
}

async fn file(
    State(lpb): State<Arc<Lpb>>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    lpb.expect(
        !headers.contains_key(header::COOKIE),
        "the member's cookies sent with a download",
    );
    let answer = match name.as_str() {
        "investments.xlsx" => &lpb.investments,
        _ => &lpb.wallet,
    };
    match answer {
        Answer::File(bytes) => bytes.clone().into_response(),
        _ => StatusCode::FORBIDDEN.into_response(),
    }
}

async fn cable(
    State(lpb): State<Arc<Lpb>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    lpb.expect(signed_in(&headers), "a socket opened without the session");
    if let Some((status, name, value)) = *lpb.refusal.lock().unwrap() {
        return (status, [(name, value)]).into_response();
    }
    upgrade
        .protocols(["actioncable-v1-json"])
        .on_upgrade(move |socket| serve_cable(lpb, socket))
}

async fn serve_cable(lpb: Arc<Lpb>, mut socket: WebSocket) {
    let mut pushes = lpb.pushes.subscribe();
    let text = |value: Value| Message::Text(value.to_string().into());
    let _ = socket.send(text(json!({ "type": "welcome" }))).await;
    let mut identifier = None;
    loop {
        tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else { return };
                let Message::Text(command) = message else { continue };
                let command: Value = serde_json::from_str(&command).unwrap();
                let asked = command["identifier"].as_str().unwrap().to_owned();
                let id: Value = serde_json::from_str(&asked).unwrap();
                lpb.expect(
                    command["command"] == "subscribe"
                        && id == json!({ "channel": "ExportChannel", "profile_id": PROFILE }),
                    "another subscription than the page's",
                );
                let _ = socket.send(text(json!({ "type": "ping", "message": 1 }))).await;
                let confirmation = json!({ "type": "confirm_subscription", "identifier": asked });
                let _ = socket.send(text(confirmation)).await;
                identifier = Some(asked);
            }
            Ok(message) = pushes.recv() => {
                if let Some(identifier) = &identifier {
                    let push = json!({ "identifier": identifier, "message": message });
                    let _ = socket.send(text(push)).await;
                }
            }
        }
    }
}

struct Server {
    lpb: Arc<Lpb>,
    reader: Reader,
}

impl Server {
    async fn start(investments: Answer, wallet: Answer) -> Self {
        Self::with(investments, wallet, false).await
    }

    async fn with(investments: Answer, wallet: Answer, challenge: bool) -> Self {
        let lpb = Arc::new(Lpb {
            investments,
            wallet,
            balance: Mutex::new("100,00"),
            public: AtomicBool::new(false),
            challenge,
            refusal: Mutex::default(),
            pushes: broadcast::channel(8).0,
            wrong: Mutex::default(),
        });
        let router = Router::new()
            .route("/", get(dashboard))
            .route("/cable", get(cable))
            .route("/store/export/{name}", get(file))
            .route("/fr/investissements/exports", post(export_investments))
            .route("/fr/mon-compte/portefeuille/exports", post(export_wallet))
            .route("/{*path}", get(page))
            .with_state(Arc::clone(&lpb));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        let noon = Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap();
        let reader = Reader::new(Settings {
            app_url: url.clone(),
            export_url: url,
            clock: Arc::new(FixedClock::new(noon)),
            export_timeout: Duration::from_millis(500),
            ..Settings::default()
        });
        Self { lpb, reader }
    }

    async fn portfolio(&self) -> Result<Value, (u16, String)> {
        let read = self.reader.portfolio(SESSION).await;
        let wrong = self.lpb.wrong.lock().unwrap().clone();
        assert!(wrong.is_empty(), "{wrong:?}");
        read.map_err(|e| (e.status.as_u16(), e.detail))
    }
}

fn workbook(sheets: &[(&str, &[&[&str]])]) -> Answer {
    let mut book = Workbook::new();
    for (name, rows) in sheets {
        let sheet = book.add_worksheet();
        sheet.set_name(*name).unwrap();
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                sheet.write_string(r as u32, c as u16, *cell).unwrap();
            }
        }
    }
    Answer::File(book.save_to_buffer().unwrap())
}

/// One loan of 1,000 with 250 repaid; `owed` is what its schedule says is left.
fn investments(owed: &str) -> Answer {
    workbook(&[
        (
            "Mes prêts - Opération",
            &[
                &[
                    "Nom du projet",
                    "Statut",
                    "Montant investi (€)",
                    "Dont capital (€)",
                ],
                &["Projet Alpha", "Finalisée", "1 000,00", "250,00"],
            ],
        ),
        (
            "Mes revenus",
            &[
                &[
                    "Projet",
                    "Échéance",
                    "Statut",
                    "Capital restant dû avant paiement (€)",
                    "Date d'échéance (JJ/MM/AAAA)",
                ],
                &["Projet Alpha", "2", "Programmée", owed, "01/07/2026"],
            ],
        ),
    ])
}

const WALLET_HEADER: &[&str] = &[
    "Nature de la transaction",
    "Montant",
    "Statut",
    "Date d’exécution",
];

fn wallet(rows: &[&[&str]]) -> Answer {
    let mut lines = vec![WALLET_HEADER];
    lines.extend_from_slice(rows);
    workbook(&[("Feuil1", &lines)])
}

const TOP_UP: &[&str] = &[
    "Crédit du compte",
    "300,00 €",
    "Réussi",
    "01/03/2026 10:00:00",
];
const SUBSCRIPTION: &[&str] = &[
    "Souscription au projet Projet Zêta",
    "-200,00 €",
    "Réussi",
    "02/03/2026 10:00:00",
];
const REPAYMENT: &[&str] = &[
    "Remboursement mensualité nº1 liée au projet Projet Alpha",
    "50,00 €",
    "Réussi",
    "03/03/2026 10:00:00",
];
const WITHDRAWAL: &[&str] = &["Retrait", "-50,00 €", "Réussi", "04/03/2026 10:00:00"];

fn amount(value: &Value) -> Decimal {
    value.to_string().trim_matches('"').parse().unwrap()
}

#[tokio::test]
async fn both_exports_and_the_balance_make_the_portfolio() {
    let server = Server::start(investments("750,00"), wallet(&[TOP_UP, SUBSCRIPTION])).await;

    let read = server.portfolio().await.unwrap();

    assert_eq!(read["currency"], "EUR");
    assert_eq!(read["loans"][0]["name"], "Projet Alpha");
    assert_eq!(read["loans"][0]["kind"], "OPERATION");
    assert_eq!(amount(&read["loansTotalEur"]), Decimal::from(750));
    assert_eq!(read["instalments"][0]["number"], 2);
    assert_eq!(read["instalments"][0]["dueOn"], "2026-07-01");
    assert_eq!(amount(&read["walletEur"]), Decimal::from(100));
    assert_eq!(
        amount(&read["walletOperationsTotalEur"]),
        Decimal::from(100)
    );
    assert_eq!(read["walletReconciled"], true);
    assert_eq!(
        read["walletOperations"][0]["executedAt"],
        "2026-03-01T10:00:00+01:00"
    );
    let pending = read["pendingSubscriptions"].as_array().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["project"], "Projet Zêta");
    assert_eq!(read["snapshotComplete"], true);
    // The cookie LPB rewrote on the way, for the next read.
    let state = read["sessionState"].as_str().unwrap();
    assert!(state.contains("renewed") && !state.contains("first"));
}

#[tokio::test]
async fn a_failed_wallet_export_leaves_the_loans_and_the_balance() {
    for failure in [
        Answer::Failed,
        Answer::Silent,
        // A loan was paid from the wallet: one with no operation cannot be true.
        Answer::Empty,
        Answer::Refused(StatusCode::INTERNAL_SERVER_ERROR),
        investments("750,00"),
    ] {
        let server = Server::start(investments("750,00"), failure).await;

        let read = server.portfolio().await.unwrap();

        assert_eq!(amount(&read["loansTotalEur"]), Decimal::from(750));
        assert_eq!(amount(&read["walletEur"]), Decimal::from(100));
        for field in [
            "walletOperations",
            "walletOperationsTotalEur",
            "walletReconciled",
            "pendingSubscriptions",
        ] {
            assert!(read[field].is_null(), "{field}: {}", read[field]);
        }
        assert_eq!(read["snapshotComplete"], false);
    }
}

/// The renewed cookies come back with the reason, and nothing an import could take for an empty
/// portfolio.
#[tokio::test]
async fn a_failed_investments_export_gives_the_renewed_session_and_the_reason() {
    for (failure, code) in [
        (Answer::Failed, "UPSTREAM_UNAVAILABLE"),
        (Answer::Silent, "UPSTREAM_UNAVAILABLE"),
        (
            Answer::Refused(StatusCode::UNPROCESSABLE_ENTITY),
            "UPSTREAM_FORMAT_CHANGED",
        ),
        (
            Answer::Refused(StatusCode::TOO_MANY_REQUESTS),
            "RATE_LIMITED",
        ),
        (
            Answer::File(b"not a workbook".to_vec()),
            "UPSTREAM_FORMAT_CHANGED",
        ),
        (
            Answer::Link("https://files.example.com/store/export/x.xlsx"),
            "UPSTREAM_FORMAT_CHANGED",
        ),
        // The two sheets disagree on what is still owed.
        (investments("900,00"), "PORTFOLIO_INCOMPLETE"),
    ] {
        let server = Server::start(failure, wallet(&[TOP_UP])).await;

        let read = server.portfolio().await.unwrap();

        let expected = json!({
            "sessionState": SESSION.replace("first", "renewed"),
            "collectionError": code
        });
        let state: Value = serde_json::from_str(read["sessionState"].as_str().unwrap()).unwrap();
        let expected_state: Value =
            serde_json::from_str(expected["sessionState"].as_str().unwrap()).unwrap();
        assert_eq!(state, expected_state);
        assert_eq!(read["collectionError"], code);
        assert_eq!(read.as_object().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn a_member_with_nothing_funded_yet_has_an_empty_portfolio() {
    let server = Server::start(Answer::Empty, wallet(&[TOP_UP, SUBSCRIPTION])).await;

    let read = server.portfolio().await.unwrap();

    assert_eq!(read["loans"], json!([]));
    assert_eq!(amount(&read["loansTotalEur"]), Decimal::ZERO);
    assert_eq!(read["pendingSubscriptions"].as_array().unwrap().len(), 1);
    assert_eq!(read["snapshotComplete"], true);
}

/// A wallet without any operation is a new member's, or a wrong answer: sent as an export not
/// read, it changes nothing for the first and keeps the second's subscriptions.
#[tokio::test]
async fn a_wallet_without_any_operation_counts_as_not_read() {
    for wallet in [Answer::Empty, wallet(&[])] {
        let server = Server::start(Answer::Empty, wallet).await;
        *server.lpb.balance.lock().unwrap() = "0,00";

        let read = server.portfolio().await.unwrap();

        assert_eq!(read["loans"], json!([]));
        assert_eq!(amount(&read["walletEur"]), Decimal::ZERO);
        for field in [
            "walletOperations",
            "walletOperationsTotalEur",
            "walletReconciled",
            "pendingSubscriptions",
        ] {
            assert!(read[field].is_null(), "{field}: {}", read[field]);
        }
        assert_eq!(read["snapshotComplete"], false);
    }
}

/// A repayment LPB refused paid nothing: it says nothing of a loan.
#[tokio::test]
async fn a_repayment_that_failed_does_not_contradict_an_empty_portfolio() {
    let refused: &[&str] = &[REPAYMENT[0], REPAYMENT[1], "Échoué", REPAYMENT[3]];
    let server = Server::start(Answer::Empty, wallet(&[TOP_UP, SUBSCRIPTION, refused])).await;

    let read = server.portfolio().await.unwrap();

    assert_eq!(read["loans"], json!([]), "{read}");
}

/// "Nothing to export" next to a repayment, or to a wallet that could not be read or whose
/// operations miss the balance, may be LPB's mistake: importing it would empty the member's loans.
#[tokio::test]
async fn an_empty_portfolio_the_wallet_does_not_confirm_is_refused() {
    let repaid = [TOP_UP, SUBSCRIPTION, REPAYMENT, WITHDRAWAL];
    for wallet in [
        wallet(&repaid),
        wallet(&[TOP_UP]),
        Answer::Empty,
        Answer::Failed,
    ] {
        let server = Server::start(Answer::Empty, wallet).await;

        let read = server.portfolio().await.unwrap();

        assert_eq!(read["collectionError"], "PORTFOLIO_INCOMPLETE");
        assert!(read["loans"].is_null());
    }
}

#[tokio::test]
async fn a_session_lpb_no_longer_knows_is_expired() {
    let server = Server::start(Answer::Empty, Answer::Empty).await;
    let stale = SESSION.replace("first", "stale");

    let read = server.reader.portfolio(&stale).await.unwrap_err();
    assert_eq!(
        (read.status.as_u16(), read.detail.as_str()),
        (401, "SESSION_EXPIRED")
    );
    let confirmed = server.reader.confirm_session(&stale).await.unwrap_err();
    assert_eq!(confirmed.detail, "SESSION_EXPIRED");

    let confirmed = server.reader.confirm_session(SESSION).await.unwrap();
    assert!(confirmed.contains("renewed"));

    // A page without the member's balance proves nothing, and no import could read it.
    server.lpb.public.store(true, Ordering::Relaxed);
    let public = server.reader.confirm_session(SESSION).await.unwrap_err();
    assert_eq!(public.detail, "UPSTREAM_FORMAT_CHANGED");
}

/// The channel is refused for the reasons a page is, and the member is told the same.
#[tokio::test]
async fn a_refused_export_channel_keeps_its_reason() {
    let server = Server::start(investments("750,00"), wallet(&[TOP_UP, SUBSCRIPTION])).await;
    for (status, name, value, expected) in [
        (403, "cf-mitigated", "challenge", "CAPTCHA_BLOCKED"),
        (429, "x-any", "", "RATE_LIMITED"),
        (302, "location", "/fr/users/sign_in", "SESSION_EXPIRED"),
        (401, "x-any", "", "SESSION_EXPIRED"),
        (503, "x-any", "", "UPSTREAM_UNAVAILABLE"),
    ] {
        let status = StatusCode::from_u16(status).unwrap();
        *server.lpb.refusal.lock().unwrap() = Some((status, name, value));

        let told = match server.portfolio().await {
            Ok(read) => read["collectionError"].as_str().unwrap().to_owned(),
            Err((_, code)) => code,
        };

        assert_eq!(told, expected, "{status}");
    }
}

#[tokio::test]
async fn a_challenge_and_an_unreadable_session_keep_their_codes() {
    let server = Server::with(Answer::Empty, Answer::Empty, true).await;
    assert_eq!(
        server.portfolio().await.unwrap_err(),
        (403, "CAPTCHA_BLOCKED".to_owned())
    );
    for state in ["", "{}", r#"{"cookies":[]}"#] {
        let error = server.reader.portfolio(state).await.unwrap_err();
        assert_eq!(
            (error.status.as_u16(), error.detail.as_str()),
            (400, "INVALID_SESSION_STATE")
        );
    }
}
