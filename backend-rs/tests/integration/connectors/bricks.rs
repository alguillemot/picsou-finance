//! The Bricks.co connector over HTTP, the sidecar stubbed. Synthetic data only.

use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::AccountType;
use picsou::ledger::sidecar::SidecarBank;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::support::{
    admin, answer, app_with_sidecar, check_kept_by_hand, count, d, fail, session_of, settle,
    sync_stored,
};

const URL: &str = "BRICKS_AUTH_URL";
const BANK: SidecarBank = SidecarBank::Bricks;
const BASE: &str = "/api/bricks";

fn contract(id: &str, refunded: bool, value: &str) -> Value {
    json!({ "propertyId": id, "name": format!("Projet {id}"), "refunded": refunded, "valueEur": value })
}

fn portfolio(contracts: Vec<Value>, total: &str, wallet: &str, state: &str) -> Value {
    json!({
        "currency": "EUR", "contracts": contracts, "contractsTotalEur": total, "walletEur": wallet,
        "snapshotComplete": true, "sessionState": state
    })
}

async fn balances(app: &picsou::testing::TestApp) -> Vec<(String, String, Decimal)> {
    picsou::db::query_as(
        "SELECT external_account_id, type::text, current_balance FROM account ORDER BY external_account_id",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap()
}

/// The contracts account's lines: name, value and cost.
async fn lines(app: &picsou::testing::TestApp) -> Vec<(String, Decimal, Decimal)> {
    picsou::db::query_as(
        "SELECT h.name, h.provider_value_eur, h.average_buy_in FROM account_holding h \
         JOIN account a ON a.id = h.account_id \
         WHERE a.external_account_id = 'bricks_contracts' ORDER BY h.name",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap()
}

/// An account per contract, as #1132 wrote it, with the points given.
async fn old_account(
    app: &picsou::testing::TestApp,
    member_id: i64,
    external_id: &str,
    account_type: AccountType,
    manual: bool,
    points: &[(&str, &str)],
) -> i64 {
    let now = app.state.clock.now();
    let mut draft = NewAccount::new(member_id, "Ancien", account_type);
    draft.provider = Some("Bricks".to_owned());
    draft.external_account_id = Some(external_id.to_owned());
    draft.is_manual = manual;
    draft.current_balance = d(points.last().map_or("0", |p| p.1));
    let id = accounts::insert(&app.state.db, &draft, now)
        .await
        .unwrap()
        .id;
    for (date, balance) in points {
        picsou::db::query(
            "INSERT INTO balance_snapshot (account_id, date, balance, invested_amount, created_at, source) \
             VALUES ($1, $2, $3, $3, $4, 'DERIVED')",
        )
        .bind(id)
        .bind(date.parse::<chrono::NaiveDate>().unwrap())
        .bind(d(balance))
        .bind(now)
        .execute(&app.state.db)
        .await
        .unwrap();
    }
    id
}

#[tokio::test]
async fn contracts_and_the_wallet_are_written_and_the_session_refreshed() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "450.00"),
                contract("p-2", true, "0.00"),
            ],
            "450.00",
            "20.05",
            "refreshed-state",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_contracts".into(),
                "CROWDFUNDING".into(),
                d("450.00")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("20.05")),
        ],
        "one account for every contract"
    );
    assert_eq!(
        lines(&app).await,
        vec![("Projet p-1".to_owned(), d("450.00"), d("450.00"))],
        "a refunded contract has no line"
    );
    assert_eq!(
        count(&app, "SELECT count(*) FROM balance_snapshot").await,
        2
    );
    let session = session_of(&app, BANK, member_id).await.unwrap();
    assert_eq!(
        app.state.crypto.decrypt(&session.session_state).unwrap(),
        "refreshed-state"
    );
}

#[tokio::test]
async fn a_contract_refunded_after_a_sync_leaves_the_account_at_zero() {
    let sidecar = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(portfolio(
            vec![contract("p-1", false, "100.00")],
            "100.00",
            "0",
            "s1",
        )))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![contract("p-1", true, "0.00")], "0.00", "100.00", "s2"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("0.00")),
            ("bricks_wallet".into(), "CHECKING".into(), d("100.00")),
        ]
    );
}

#[tokio::test]
async fn a_contract_bricks_no_longer_lists_loses_its_line() {
    let sidecar = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(portfolio(
            vec![
                contract("p-1", false, "100.00"),
                contract("p-2", false, "50.00"),
            ],
            "150.00",
            "0",
            "s1",
        )))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![contract("p-1", false, "100.00")], "100.00", "0", "s2"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_contracts".into(),
                "CROWDFUNDING".into(),
                d("100.00")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
}

#[tokio::test]
async fn a_relabelled_contracts_account_is_still_synced() {
    let sidecar = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(portfolio(
            vec![contract("p-1", false, "100.00")],
            "100.00",
            "0",
            "s1",
        )))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    answer(&sidecar, "/portfolio", portfolio(vec![], "0.00", "0", "s2")).await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    sync_stored(&app, &client, BANK, member_id, BASE).await;
    let id: i64 = picsou::db::query_scalar(
        "SELECT id FROM account WHERE external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let renamed = client
        .put(&format!("/api/accounts/{id}"))
        .json(&json!({
            "name": "Projet p-1", "type": "CROWDFUNDING", "provider": "Custom",
            "currency": "EUR", "isManual": false
        }))
        .send()
        .await;
    assert_eq!(renamed.status, 200);
    assert_eq!(renamed.json()["provider"], "Custom");

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("0")),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
}

#[tokio::test]
async fn the_migration_spares_manual_accounts_and_other_members() {
    let sidecar = MockServer::start().await;
    answer(&sidecar, "/portfolio", portfolio(vec![], "0.00", "0", "s1")).await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    let other_id = app.create_managed_member("Other").await;
    for (member, external_id, manual) in [
        (member_id, "bricks_property_converted", true),
        (other_id, "bricks_property_other", false),
    ] {
        picsou::db::query(
            "INSERT INTO account (member_id, name, type, provider, currency, current_balance, \
             is_manual, color, external_account_id) \
             VALUES ($1, 'Projet', 'CROWDFUNDING', 'Bricks', 'EUR', 70, $2, '#000000', $3)",
        )
        .bind(member)
        .bind(manual)
        .bind(external_id)
        .execute(&app.state.db)
        .await
        .unwrap();
    }

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_property_converted".into(),
                "CROWDFUNDING".into(),
                d("70")
            ),
            (
                "bricks_property_other".into(),
                "CROWDFUNDING".into(),
                d("70")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
}

#[tokio::test]
async fn contracts_that_miss_the_total_write_nothing() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![contract("p-1", false, "450.00")], "450.01", "0", "s"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["lastSyncError"], "PORTFOLIO_INCOMPLETE");
    assert_eq!(status["isActive"], true);
    assert_eq!(count(&app, "SELECT count(*) FROM account").await, 0);
}

#[tokio::test]
async fn an_expired_session_waits_for_the_member_to_reconnect() {
    let sidecar = MockServer::start().await;
    fail(
        &sidecar,
        "/portfolio",
        401,
        json!({ "detail": "SESSION_EXPIRED" }),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["lastSyncError"], "SESSION_EXPIRED");
    assert_eq!(status["isActive"], false);
}

#[tokio::test]
async fn the_login_sends_the_email_then_the_code_and_maps_a_wrong_code() {
    let sidecar = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/initiate"))
        .and(body_json(
            json!({ "email": "member@example.test", "password": "secret" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "processId": "p-1", "mfaRequired": true, "mfaType": "OTP", "sessionState": null
        })))
        .expect(1)
        .mount(&sidecar)
        .await;
    Mock::given(method("POST"))
        .and(path("/complete"))
        .and(body_json(json!({ "processId": "p-1", "code": "000000" })))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "detail": "INVALID_OTP" })))
        .mount(&sidecar)
        .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let initiated = client
        .post("/api/bricks/auth/initiate")
        .json(&json!({ "email": "member@example.test", "password": "secret" }))
        .send()
        .await;
    let wrong = client
        .post("/api/bricks/auth/complete")
        .json(&json!({ "processId": "p-1", "code": "000000" }))
        .send()
        .await;
    let malformed = client
        .post("/api/bricks/auth/complete")
        .json(&json!({ "processId": "p-1", "code": "12a" }))
        .send()
        .await;

    assert_eq!(initiated.status, 200, "{}", initiated.text());
    assert_eq!(initiated.json()["mfaType"], "OTP");
    assert_eq!(wrong.json()["code"], "INVALID_OTP");
    assert_eq!(malformed.status, 422);
    assert!(session_of(&app, BANK, member_id).await.is_none());
}

#[tokio::test]
async fn codes_have_their_own_rate_limit_apart_from_sign_ins() {
    let sidecar = MockServer::start().await;
    fail(
        &sidecar,
        "/initiate",
        401,
        json!({ "detail": "INVALID_CREDENTIALS" }),
    )
    .await;
    fail(
        &sidecar,
        "/complete",
        400,
        json!({ "detail": "INVALID_OTP" }),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, _) = admin(&app).await;
    let sign_in = json!({ "email": "member@example.test", "password": "secret" });
    for _ in 0..5 {
        client
            .post("/api/bricks/auth/initiate")
            .json(&sign_in)
            .send()
            .await;
    }
    let code = json!({ "processId": "p-1", "code": "000000" });

    let limited = client
        .post("/api/bricks/auth/initiate")
        .json(&sign_in)
        .send()
        .await;
    let wrong = client
        .post("/api/bricks/auth/complete")
        .json(&code)
        .send()
        .await;

    assert_eq!(limited.status, 429);
    assert_eq!(
        wrong.json()["code"],
        "INVALID_OTP",
        "a code is still checked after five sign-ins"
    );
}

#[tokio::test]
async fn the_accounts_per_contract_are_migrated_with_their_curve_and_their_goals() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "900.00"),
                contract("p-2", false, "300.00"),
            ],
            "1200.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;
    let crowdfunding = AccountType::Crowdfunding;
    let first = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        crowdfunding,
        false,
        &[("2026-01-12", "1000"), ("2026-01-14", "900")],
    )
    .await;
    let second = old_account(
        &app,
        member_id,
        "bricks_property_p-2",
        crowdfunding,
        false,
        &[("2026-01-13", "300")],
    )
    .await;
    // Resold before the migration: at 0, it must not keep a goal from being carried over.
    old_account(
        &app,
        member_id,
        "bricks_property_gone",
        crowdfunding,
        false,
        &[("2026-01-12", "200"), ("2026-01-13", "0")],
    )
    .await;
    let goal = client
        .post("/api/goals")
        .json(&json!({
            "name": "Apport", "type": "SAVINGS_TARGET", "targetAmount": 10000,
            "deadline": "2027-01-31", "accountIds": [first, second]
        }))
        .send()
        .await;
    assert_eq!(goal.status, 201, "{}", goal.text());

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_contracts".into(),
                "CROWDFUNDING".into(),
                d("1200.00")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
    let curve: Vec<(chrono::NaiveDate, Decimal)> = picsou::db::query_as(
        "SELECT s.date, s.balance FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts' ORDER BY s.date",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    let expected: Vec<(chrono::NaiveDate, Decimal)> = [
        ("2026-01-12", "1200"),
        ("2026-01-13", "1300"),
        ("2026-01-14", "1200"),
        ("2026-01-15", "1200"),
        ("2026-01-16", "1200"),
    ]
    .iter()
    .map(|(day, value)| (day.parse().unwrap(), d(value)))
    .collect();
    assert_eq!(curve, expected);
    let linked: Vec<String> = picsou::db::query_scalar(
        "SELECT a.external_account_id FROM goal_account g JOIN account a ON a.id = g.account_id",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, vec!["bricks_contracts".to_owned()]);
    let deleted: Value = client.get("/api/accounts/deleted").send().await.json();
    assert_eq!(deleted.as_array().map(Vec::len), Some(0), "{deleted}");

    // A second import changes nothing.
    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;
    assert_eq!(count(&app, "SELECT count(*) FROM account").await, 2);
    assert_eq!(
        count(&app, "SELECT count(*) FROM balance_snapshot").await,
        6
    );
}

#[tokio::test]
async fn a_retyped_account_is_migrated_and_an_empty_visible_one_does_not_unhide_the_rest() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![contract("p-1", false, "100.00")], "100.00", "0", "s1"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;
    let retyped = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::Other,
        false,
        &[("2026-01-12", "100")],
    )
    .await;
    old_account(
        &app,
        member_id,
        "bricks_property_gone",
        AccountType::Crowdfunding,
        false,
        &[("2026-01-12", "2000"), ("2026-01-13", "0")],
    )
    .await;
    picsou::db::query("UPDATE account SET hidden = TRUE WHERE id = $1")
        .bind(retyped)
        .execute(&app.state.db)
        .await
        .unwrap();

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_contracts".into(),
                "CROWDFUNDING".into(),
                d("100.00")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
    let hidden: bool = picsou::db::query_scalar(
        "SELECT hidden FROM account WHERE external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert!(hidden);
    let past: Decimal = picsou::db::query_scalar(
        "SELECT s.balance FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts' AND s.date = $1",
    )
    .bind("2026-01-12".parse::<chrono::NaiveDate>().unwrap())
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(past, d("2100"), "the emptied account's past is kept too");
}

#[tokio::test]
async fn a_contract_refunded_since_the_last_sync_and_a_manual_flag_do_not_stop_the_migration() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "900.00"),
                contract("p-2", true, "0.00"),
            ],
            "900.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    let mut ids = Vec::new();
    // p-1 carries the manual flag a round trip through another type leaves; p-2 too, and still
    // shows its last balance.
    for (external_id, manual, balance) in [
        ("bricks_property_p-1", true, "800"),
        ("bricks_property_p-2", true, "200"),
    ] {
        ids.push(
            old_account(
                &app,
                member_id,
                external_id,
                AccountType::Crowdfunding,
                manual,
                &[("2026-01-12", balance)],
            )
            .await,
        );
    }
    let goal = client
        .post("/api/goals")
        .json(&json!({
            "name": "Apport", "type": "SAVINGS_TARGET", "targetAmount": 10000,
            "deadline": "2030-01-31", "accountIds": [ids[0]]
        }))
        .send()
        .await;
    assert_eq!(goal.status, 201, "{}", goal.text());

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(
        balances(&app).await,
        vec![
            (
                "bricks_contracts".into(),
                "CROWDFUNDING".into(),
                d("900.00")
            ),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
    let linked: Vec<String> = picsou::db::query_scalar(
        "SELECT a.external_account_id FROM goal_account g JOIN account a ON a.id = g.account_id",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, vec!["bricks_contracts".to_owned()]);
}

#[tokio::test]
async fn a_contract_in_no_old_account_is_neither_hidden_nor_counted_in_a_goal() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "500.00"),
                contract("p-3", false, "2000.00"),
            ],
            "2500.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;
    let first = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::Crowdfunding,
        false,
        &[("2026-01-12", "500")],
    )
    .await;
    let goal = client
        .post("/api/goals")
        .json(&json!({
            "name": "Apport", "type": "SAVINGS_TARGET", "targetAmount": 10000,
            "deadline": "2030-01-31", "accountIds": [first]
        }))
        .send()
        .await;
    assert_eq!(goal.status, 201, "{}", goal.text());
    picsou::db::query("UPDATE account SET hidden = TRUE WHERE id = $1")
        .bind(first)
        .execute(&app.state.db)
        .await
        .unwrap();

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    let (balance, hidden): (Decimal, bool) = picsou::db::query_as(
        "SELECT current_balance, hidden FROM account WHERE external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!((balance, hidden), (d("2500.00"), false));
    let past: Decimal =
        picsou::db::query_scalar("SELECT balance FROM balance_snapshot WHERE date = $1")
            .bind("2026-01-12".parse::<chrono::NaiveDate>().unwrap())
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    assert_eq!(past, d("500"), "a hidden account's past is not lost");
    assert_eq!(count(&app, "SELECT count(*) FROM goal_account").await, 0);
}

#[tokio::test]
async fn the_past_drawn_for_a_property_is_not_taken_for_the_contracts() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![contract("p-1", false, "1000.00")],
            "1000.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;
    let id = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::RealEstate,
        false,
        &[("2018-01-01", "200000"), ("2026-01-14", "1000")],
    )
    .await;
    picsou::db::query(
        "UPDATE balance_snapshot SET carried_back = TRUE WHERE account_id = $1 AND balance = 200000",
    )
    .bind(id)
    .execute(&app.state.db)
    .await
    .unwrap();

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    let past: Vec<Decimal> = picsou::db::query_scalar(
        "SELECT s.balance FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts' ORDER BY s.date",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(past, vec![d("1000"), d("1000"), d("1000")]);
}

#[tokio::test]
async fn an_account_spared_by_the_migration_stays_once_turned_back_into_crowdfunding() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "100.00"),
                contract("p-2", false, "50.00"),
            ],
            "150.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    let kept = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::PeerLoan,
        true,
        &[("2026-01-12", "70")],
    )
    .await;
    sync_stored(&app, &client, BANK, member_id, BASE).await;
    picsou::db::query("UPDATE account SET type = 'CROWDFUNDING' WHERE id = $1")
        .bind(kept)
        .execute(&app.state.db)
        .await
        .unwrap();

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("50.00")),
            ("bricks_property_p-1".into(), "CROWDFUNDING".into(), d("70")),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ],
        "neither deleted with its past nor counted twice"
    );
}

#[tokio::test]
async fn a_read_with_no_contract_empties_the_old_accounts_and_migrates_nothing() {
    let sidecar = MockServer::start().await;
    answer(&sidecar, "/portfolio", portfolio(vec![], "0.00", "0", "s1")).await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    let old = old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::Crowdfunding,
        false,
        &[("2026-01-12", "900")],
    )
    .await;
    let goal = client
        .post("/api/goals")
        .json(&json!({
            "name": "Apport", "type": "SAVINGS_TARGET", "targetAmount": 10000,
            "deadline": "2030-01-31", "accountIds": [old]
        }))
        .send()
        .await;
    assert_eq!(goal.status, 201, "{}", goal.text());

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_property_p-1".into(), "CROWDFUNDING".into(), d("0")),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ]
    );
    let linked: Vec<i64> = picsou::db::query_scalar("SELECT account_id FROM goal_account")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    assert_eq!(linked, vec![old]);
}

#[tokio::test]
async fn a_contract_the_member_keeps_by_hand_gets_no_line() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![
                contract("p-1", false, "100.00"),
                contract("p-2", false, "50.00"),
            ],
            "150.00",
            "0",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    old_account(
        &app,
        member_id,
        "bricks_property_p-1",
        AccountType::PeerLoan,
        true,
        &[("2026-01-12", "70")],
    )
    .await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("50.00")),
            ("bricks_property_p-1".into(), "PEER_LOAN".into(), d("70")),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ],
        "the member's own account is not counted twice"
    );
}

#[tokio::test]
async fn a_contracts_account_the_member_converted_is_left_alone() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![contract("p-1", false, "450.00")],
            "450.00",
            "20.05",
            "s1",
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    old_account(
        &app,
        member_id,
        "bricks_contracts",
        AccountType::PeerLoan,
        true,
        &[("2026-01-12", "70")],
    )
    .await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "PEER_LOAN".into(), d("70")),
            ("bricks_wallet".into(), "CHECKING".into(), d("20.05")),
        ]
    );
}

#[tokio::test]
async fn an_account_the_member_keeps_by_hand_is_left_alone_while_still_listed() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        portfolio(
            vec![contract("p-1", false, "450.00")],
            "450.00",
            "20.05",
            "refreshed-state",
        ),
    )
    .await;
    check_kept_by_hand(BANK, URL, BASE, &sidecar, "bricks_contracts").await;
}
