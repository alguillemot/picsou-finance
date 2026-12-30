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

/// An account an earlier version wrote, or the member converted.
async fn existing_account(
    app: &picsou::testing::TestApp,
    member_id: i64,
    external_id: &str,
    account_type: AccountType,
    manual: bool,
    balance: &str,
) {
    let mut draft = NewAccount::new(member_id, "Ancien", account_type);
    draft.provider = Some("Bricks".to_owned());
    draft.external_account_id = Some(external_id.to_owned());
    draft.is_manual = manual;
    draft.current_balance = d(balance);
    accounts::insert(&app.state.db, &draft, app.state.clock.now())
        .await
        .unwrap();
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
        count(
            &app,
            "SELECT count(*) FROM account WHERE external_account_id = 'bricks_contracts' AND name = 'Bricks'"
        )
        .await,
        1,
        "the account carries the platform's name"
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
async fn emptying_the_old_accounts_spares_manual_ones_and_other_members() {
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
async fn the_accounts_per_contract_go_to_zero_and_a_manual_one_keeps_its_contract() {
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
    let (client, member_id) = admin(&app).await;
    for (id, account_type, manual, balance) in [
        ("p-1", AccountType::Crowdfunding, false, "1000"),
        ("p-2", AccountType::PeerLoan, true, "70"),
        ("gone", AccountType::Crowdfunding, false, "200"),
    ] {
        let external_id = format!("bricks_property_{id}");
        existing_account(&app, member_id, &external_id, account_type, manual, balance).await;
    }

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
            ("bricks_property_gone".into(), "CROWDFUNDING".into(), d("0")),
            ("bricks_property_p-1".into(), "CROWDFUNDING".into(), d("0")),
            ("bricks_property_p-2".into(), "PEER_LOAN".into(), d("70")),
            ("bricks_wallet".into(), "CHECKING".into(), d("0")),
        ],
        "no contract is counted twice"
    );
    assert_eq!(
        lines(&app).await,
        vec![("Projet p-1".to_owned(), d("900.00"), d("900.00"))]
    );
}

#[tokio::test]
async fn a_contracts_account_the_member_made_manual_is_left_alone_whatever_its_type() {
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
    existing_account(
        &app,
        member_id,
        "bricks_contracts",
        AccountType::Crowdfunding,
        true,
        "70",
    )
    .await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("70")),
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

fn operation(id: &str, kind: &str, status: &str, at: &str, value: &str) -> Value {
    json!({
        "id": id, "kind": kind, "status": status, "at": format!("{at}T10:00:00+00:00"),
        "valueEur": value, "propertyId": null, "propertyName": null, "parts": null
    })
}

fn with_wallet(mut portfolio: Value, operations: Vec<Value>, reconciled: bool) -> Value {
    portfolio["walletOperations"] = json!(operations);
    portfolio["walletReconciled"] = json!(reconciled);
    portfolio
}

/// The wallet's transactions: id, amount, type, whether the budget leaves it out.
async fn transactions(
    app: &picsou::testing::TestApp,
) -> Vec<(String, Decimal, Option<String>, bool)> {
    picsou::db::query_as(
        "SELECT external_id, amount, tx_type::text, budget_neutral FROM \"transaction\" \
         ORDER BY external_id",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_wallet_history_is_imported_once_and_a_purchase_called_off_is_taken_out() {
    let sidecar = MockServer::start().await;
    let purchase = |status| operation("o-2", "primary_purchase", status, "2026-01-12", "-400.00");
    let others = || {
        vec![
            operation("o-1", "topup_card", "confirmed", "2026-01-10", "1000.00"),
            operation(
                "o-3",
                "recurring_revenue",
                "confirmed",
                "2026-01-14",
                "10.00",
            ),
            operation("o-4", "withholding_tax", "confirmed", "2026-01-14", "-3.00"),
            operation("o-5", "topup_card", "declined", "2026-01-14", "50.00"),
        ]
    };
    let mut first = others();
    first.push(purchase("confirmed"));
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(with_wallet(
            portfolio(
                vec![contract("p-1", false, "400.00")],
                "400.00",
                "607.00",
                "s1",
            ),
            first,
            true,
        )))
        .up_to_n_times(2)
        .mount(&sidecar)
        .await;
    let mut second = others();
    second.push(purchase("canceled"));
    answer(
        &sidecar,
        "/portfolio",
        with_wallet(portfolio(vec![], "0.00", "1007.00", "s2"), second, true),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    let written = transactions(&app).await;
    let brief: Vec<(&str, Decimal, bool)> = written
        .iter()
        .map(|(id, amount, _, neutral)| (id.as_str(), *amount, *neutral))
        .collect();
    assert_eq!(
        brief,
        vec![
            ("o-1", d("1000.00"), false),
            ("o-2", d("-400.00"), true),
            ("o-3", d("10.00"), false),
            ("o-4", d("-3.00"), false),
        ]
    );
    assert_eq!(written[2].2.as_deref(), Some("INTEREST"));
    assert_eq!(written[3].2.as_deref(), Some("FEE"));
    let past: Decimal = picsou::db::query_scalar(
        "SELECT s.balance FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_wallet' AND s.date <= $1 ORDER BY s.date DESC LIMIT 1",
    )
    .bind("2026-01-13".parse::<chrono::NaiveDate>().unwrap())
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(past, d("600.00"));

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;
    assert_eq!(
        transactions(&app).await,
        written,
        "nothing is written twice"
    );

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;
    let ids: Vec<String> = transactions(&app).await.into_iter().map(|t| t.0).collect();
    assert_eq!(ids, vec!["o-1", "o-3", "o-4"]);
}

#[tokio::test]
async fn a_wallet_history_that_misses_the_balance_is_not_imported() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/portfolio",
        with_wallet(
            portfolio(vec![], "0.00", "20.00", "s1"),
            vec![operation(
                "o-1",
                "topup_card",
                "confirmed",
                "2026-01-10",
                "10.00",
            )],
            false,
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert!(transactions(&app).await.is_empty());
    assert_eq!(
        balances(&app).await,
        vec![("bricks_wallet".into(), "CHECKING".into(), d("20.00"))]
    );
}

#[tokio::test]
async fn a_royalty_contract_gains_what_bricks_revalued_it_by() {
    let sidecar = MockServer::start().await;
    let mut royalty = contract("p-1", false, "450.00");
    royalty["details"] = json!({
        "contractType": "royalty", "costEur": "500.00",
        "capitalReturned": [{ "at": "2026-01-10T10:00:00+00:00", "valueEur": "100.00" }]
    });
    let mut bond = contract("p-2", false, "600.00");
    bond["details"] = json!({
        "contractType": "obligation", "costEur": "1000.00", "capitalReturned": []
    });
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![royalty, bond], "1050.00", "0", "s1"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        lines(&app).await,
        vec![
            ("Projet p-1".to_owned(), d("450.00"), d("400.00")),
            ("Projet p-2".to_owned(), d("600.00"), d("600.00")),
        ],
        "the capital a bond repaid is not a loss"
    );
    let invested: Decimal = picsou::db::query_scalar(
        "SELECT s.invested_amount FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(invested, d("1000.00"));
}

fn details(kind: &str, paid: &str, returned: Value, revenues: Value) -> Value {
    json!({
        "contractType": kind, "status": null, "investedAt": "2025-01-01T10:00:00+00:00",
        "interestRate": 10, "costEur": paid, "capitalReturned": returned, "revenues": revenues
    })
}

#[tokio::test]
async fn a_defaulted_bond_worth_less_has_not_repaid_the_difference() {
    let sidecar = MockServer::start().await;
    let mut bond = contract("p-1", false, "600.00");
    bond["details"] = details("obligation", "1000.00", json!([]), json!([]));
    bond["details"]["status"] = json!("repayment-default");
    // Worth nothing: no line, but it must not vanish.
    let mut worthless = bond.clone();
    worthless["propertyId"] = json!("p-2");
    worthless["valueEur"] = json!("0.00");
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![bond, worthless], "600.00", "0", "s1"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    assert_eq!(lines(&app).await.len(), 1);
    let sheets: Vec<(Decimal, Decimal, bool)> = picsou::db::query_as(
        "SELECT invested_eur, capital_repaid_eur, late FROM crowdfunding_loan",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(sheets, vec![(d("1000.00"), d("0"), true); 2]);
}

#[tokio::test]
async fn a_contract_worth_nothing_at_the_first_sync_still_has_its_sheet() {
    let sidecar = MockServer::start().await;
    let mut royalty = contract("p-1", false, "0.00");
    royalty["details"] = details("royalty", "1000.00", json!([]), json!([]));
    answer(
        &sidecar,
        "/portfolio",
        portfolio(vec![royalty], "0.00", "0", "s1"),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert!(lines(&app).await.is_empty());
    assert_eq!(
        count(&app, "SELECT count(*) FROM crowdfunding_loan").await,
        1
    );
    let invested: Decimal = picsou::db::query_scalar(
        "SELECT s.invested_amount FROM balance_snapshot s JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    assert_eq!(invested, d("1000"), "the loss shows");
}

#[tokio::test]
async fn each_contract_has_a_sheet_with_what_it_paid() {
    let sidecar = MockServer::start().await;
    let amount = |day: &str, value: &str| json!({ "at": format!("{day}T10:00:00+00:00"), "valueEur": value });
    let answered = |revenues: Value| {
        let mut royalty = contract("p-1", false, "450.00");
        royalty["details"] = details(
            "royalty",
            "500.00",
            json!([amount("2025-03-01", "100.00")]),
            json!([amount("2025-02-01", "10.00"), amount("2025-04-01", "20.00")]),
        );
        let mut bond = contract("p-2", false, "300.00");
        bond["details"] = details("obligation", "1000.00", json!([]), revenues);
        bond["details"]["status"] = json!("repayment-delay");
        // Too little is known of this one: a line, no sheet.
        let unknown = contract("p-3", false, "50.00");
        // Partly sold: what was put in is unknown.
        let mut partly = contract("p-4", false, "70.00");
        partly["details"] = details("royalty", "0", json!([]), json!([]));
        partly["details"]["costEur"] = json!(null);
        // All it cost is back, and it is still worth something.
        let mut paid_back = contract("p-5", false, "30.00");
        let returned = json!([amount("2025-03-01", "100.00")]);
        paid_back["details"] = details("royalty", "100.00", returned, json!([]));
        portfolio(
            vec![royalty, bond, unknown, partly, paid_back],
            "900.00",
            "0",
            "s1",
        )
    };
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answered(json!([]))))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    // The bond's revenues cannot be read any more.
    answer(&sidecar, "/portfolio", answered(json!(null))).await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2026-01-16T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;

    let status = sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(status["syncStatus"], "SUCCESS", "{status}");
    let id: i64 = picsou::db::query_scalar(
        "SELECT id FROM account WHERE external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let url = format!("/api/accounts/{id}/loans");
    let sheets: Value = client.get(&url).send().await.json();
    let tickers: Vec<String> = picsou::db::query_scalar("SELECT ticker FROM account_holding")
        .fetch_all(&app.state.db)
        .await
        .unwrap();
    let rows = sheets.as_array().unwrap();
    assert_eq!(rows.len(), 3, "{sheets}");
    let (royalty, bond) = (&rows[0], &rows[1]);
    assert_eq!(royalty["provider"], "BRICKS");
    assert_eq!(royalty["product"], "ROYALTY");
    assert_eq!(royalty["state"], "ONGOING");
    assert_eq!(royalty["ratePercent"], Value::Null, "no rate is promised");
    assert_eq!(royalty["collectedOn"], "2025-01-01");
    for (field, value) in [
        ("investedEur", 500.0),
        ("capitalRepaidEur", 100.0),
        ("remainingEur", 400.0),
        ("interestEur", 30.0),
    ] {
        assert_eq!(royalty[field].as_f64(), Some(value), "{field}: {royalty}");
    }
    assert_eq!(bond["product"], "BOND");
    assert_eq!(bond["state"], "LATE");
    assert_eq!(bond["status"], "repayment-delay");
    assert_eq!(bond["ratePercent"].as_f64(), Some(10.0));
    assert_eq!(bond["capitalRepaidEur"].as_f64(), Some(700.0));
    assert_eq!(bond["remainingEur"].as_f64(), Some(300.0));
    for sheet in rows {
        assert_eq!(
            sheet["stale"], false,
            "one that paid nothing yet is read too"
        );
        assert!(
            tickers.iter().any(|t| sheet["ticker"] == t.as_str()),
            "{sheet}"
        );
    }

    app.clock.set("2026-01-16T11:05:00Z".parse().unwrap());
    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    let sheets: Value = client.get(&url).send().await.json();
    let rows = sheets.as_array().unwrap();
    assert_eq!(rows.len(), 3, "{sheets}");
    assert_eq!(rows[0]["stale"], false);
    assert_eq!(rows[0]["interestEur"].as_f64(), Some(30.0), "never doubled");
    assert_eq!(rows[1]["stale"], true, "kept, with its age");
    assert_eq!(rows[1]["state"], "LATE", "unread is not on time");
}

#[tokio::test]
async fn a_contract_sold_since_closes_its_sheet_with_what_it_earned() {
    let sidecar = MockServer::start().await;
    let on = |id: &str, kind: &str, at: &str, value: &str| {
        let mut row = operation(id, kind, "confirmed", at, value);
        row["propertyId"] = json!("p-1");
        row["propertyName"] = json!("Projet p-1");
        row
    };
    let bought = || {
        vec![
            operation("o-1", "topup_card", "confirmed", "2025-01-01", "1000.00"),
            on("o-2", "primary_purchase", "2025-01-02", "-1000.00"),
        ]
    };
    let mut held = contract("p-1", false, "1000.00");
    held["details"] = details("royalty", "1000.00", json!([]), json!([]));
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(with_wallet(
            portfolio(vec![held], "1000.00", "0", "s1"),
            bought(),
            true,
        )))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    let mut payout = operation(
        "o-3",
        "recurring_revenue",
        "confirmed",
        "2025-02-01",
        "20.00",
    );
    payout["parts"] = json!([{ "propertyName": "Projet p-1", "valueEur": "20.00" }]);
    let mut operations = bought();
    operations.push(payout);
    operations.push(on("o-4", "selling_deal", "2025-03-01", "900.00"));
    answer(
        &sidecar,
        "/portfolio",
        with_wallet(portfolio(vec![], "0.00", "920.00", "s2"), operations, true),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    app.clock.set("2025-01-10T11:00:00Z".parse().unwrap());
    let (client, member_id) = admin(&app).await;
    sync_stored(&app, &client, BANK, member_id, BASE).await;

    let past: Vec<(chrono::NaiveDate, Decimal, Decimal)> = picsou::db::query_as(
        "SELECT s.date, s.balance, s.invested_amount FROM balance_snapshot s \
         JOIN account a ON a.id = s.account_id \
         WHERE a.external_account_id = 'bricks_contracts' ORDER BY s.date",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(past.len(), 9, "from the purchase to today: {past:?}");
    assert_eq!(past[0].0, "2025-01-02".parse().unwrap());
    assert!(
        past.iter()
            .all(|(_, value, cost)| *value == d("1000") && value == cost)
    );

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;

    let id: i64 = picsou::db::query_scalar(
        "SELECT id FROM account WHERE external_account_id = 'bricks_contracts'",
    )
    .fetch_one(&app.state.db)
    .await
    .unwrap();
    let sheets: Value = client
        .get(&format!("/api/accounts/{id}/loans"))
        .send()
        .await
        .json();
    let rows = sheets.as_array().unwrap();
    assert_eq!(rows.len(), 1, "the same sheet, closed: {sheets}");
    assert_eq!(rows[0]["state"], "FINISHED");
    assert_eq!(rows[0]["ticker"], Value::Null);
    assert_eq!(rows[0]["stale"], false);
    for (field, value) in [
        ("investedEur", 1000.0),
        ("capitalRepaidEur", 900.0),
        ("interestEur", 20.0),
        ("realizedEur", -80.0),
    ] {
        assert_eq!(rows[0][field].as_f64(), Some(value), "{field}: {sheets}");
    }
}

#[tokio::test]
async fn contracts_all_sold_before_the_first_sync_still_have_their_sheets() {
    let sidecar = MockServer::start().await;
    let on = |id: &str, kind: &str, at: &str, value: &str| {
        let mut row = operation(id, kind, "confirmed", at, value);
        row["propertyId"] = json!("p-1");
        row["propertyName"] = json!("Projet p-1");
        row["contractType"] = json!("royalty");
        row
    };
    let operations = vec![
        operation("o-1", "topup_card", "confirmed", "2025-01-01", "1000.00"),
        on("o-2", "primary_purchase", "2025-01-02", "-1000.00"),
        on("o-3", "selling_deal", "2025-03-01", "900.00"),
    ];
    answer(
        &sidecar,
        "/portfolio",
        with_wallet(portfolio(vec![], "0.00", "900.00", "s1"), operations, true),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;

    sync_stored(&app, &client, BANK, member_id, BASE).await;

    assert_eq!(
        balances(&app).await,
        vec![
            ("bricks_contracts".into(), "CROWDFUNDING".into(), d("0")),
            ("bricks_wallet".into(), "CHECKING".into(), d("900.00")),
        ]
    );
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM crowdfunding_loan WHERE repaid = TRUE"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn a_sheet_follows_what_the_wallet_says_of_a_contract() {
    let sidecar = MockServer::start().await;
    let on = |id: &str, contract: &str, kind: &str, at: &str, value: &str| {
        let mut row = operation(id, kind, "confirmed", at, value);
        row["propertyId"] = json!(contract);
        row["propertyName"] = json!(format!("Projet {contract}"));
        row["contractType"] = json!("obligation");
        row
    };
    // p-1 repays 300, p-2 is called off after the first sync, p-3 was sold and is bought again.
    let history = vec![
        operation("o-1", "topup_card", "confirmed", "2025-01-01", "3000.00"),
        on("o-2", "p-1", "primary_purchase", "2025-01-02", "-1000.00"),
        on(
            "o-3",
            "p-1",
            "obligation_principal_repayment_partial",
            "2025-02-01",
            "300.00",
        ),
        on("o-4", "p-2", "primary_purchase", "2025-01-03", "-500.00"),
        on("o-5", "p-3", "primary_purchase", "2025-01-03", "-200.00"),
        on("o-6", "p-3", "selling_deal", "2025-01-04", "200.00"),
    ];
    let held = |id: &str, value: &str, paid: &str, status: &str| {
        let mut row = contract(id, false, value);
        row["details"] = details("obligation", paid, json!([]), json!([]));
        row["details"]["status"] = json!(status);
        row
    };
    Mock::given(method("POST"))
        .and(path("/portfolio"))
        .respond_with(ResponseTemplate::new(200).set_body_json(with_wallet(
            portfolio(
                vec![
                    held("p-1", "700.00", "1000.00", "repayment-ongoing"),
                    held("p-2", "500.00", "500.00", "repayment-ongoing"),
                    held("p-4", "0.00", "50.00", "repayment-default"),
                ],
                "1200.00",
                "1800.00",
                "s1",
            ),
            history.clone(),
            true,
        )))
        .up_to_n_times(1)
        .mount(&sidecar)
        .await;
    let mut later = history;
    later[3]["status"] = json!("canceled");
    later.push(on("o-7", "p-3", "buying_deal", "2025-03-01", "-100.00"));
    let mut again = held("p-3", "100.00", "0", "repayment-ongoing");
    again["details"]["costEur"] = json!(null);
    answer(
        &sidecar,
        "/portfolio",
        with_wallet(
            portfolio(
                vec![
                    held("p-1", "700.00", "1000.00", "repayment-default"),
                    again,
                    held("p-4", "0.00", "50.00", "repayment-default"),
                ],
                "800.00",
                "2200.00",
                "s2",
            ),
            later,
            true,
        ),
    )
    .await;
    let app = app_with_sidecar(URL, &sidecar).await;
    let (client, member_id) = admin(&app).await;
    let sheets = async || -> Vec<(String, Decimal, bool)> {
        picsou::db::query_as(
            "SELECT project_key, capital_repaid_eur, repaid FROM crowdfunding_loan ORDER BY project_key",
        )
        .fetch_all(&app.state.db)
        .await
        .unwrap()
    };

    sync_stored(&app, &client, BANK, member_id, BASE).await;
    assert_eq!(
        sheets().await,
        vec![
            ("p-1".to_owned(), d("300"), false),
            ("p-2".to_owned(), d("0"), false),
            ("p-3".to_owned(), d("200"), true),
            ("p-4".to_owned(), d("0"), false),
        ]
    );
    let capital: Vec<Decimal> = picsou::db::query_scalar(
        "SELECT capital_eur FROM crowdfunding_instalment ORDER BY paid_on",
    )
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    assert_eq!(
        capital,
        vec![d("200"), d("300")],
        "what the bond repaid is among its payments"
    );
    // The member takes p-4 over.
    let theirs = "bricks_property_p-4";
    existing_account(&app, member_id, theirs, AccountType::PeerLoan, true, "50").await;

    assert_eq!(client.post("/api/bricks/sync").send().await.status, 202);
    settle(&app).await;
    assert_eq!(
        sheets().await,
        vec![("p-1".to_owned(), d("300"), false)],
        "what it repaid before its default stays"
    );
}
