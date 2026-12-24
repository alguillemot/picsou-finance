//! The operations of a pushed snapshot (#1264): booked once, corrected in place when the source
//! sends them again with other figures, and never against what the member set by hand.

use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction, Transaction, TransactionType};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp, epoch};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::snapshot_hook::{d, envelope, points, push};

struct Fixture {
    app: TestApp,
    alice: Client,
    member_id: i64,
    key: String,
}

async fn fixture() -> Fixture {
    let app = TestApp::with_admin().await;
    let (user_id, member_id) = app.create_member("alice", "password-1234").await;
    let key = app
        .create_access_key(user_id, &["accounts:write", "transactions:write"])
        .await;
    let alice = app.login("alice", "password-1234").await;
    Fixture {
        app,
        alice,
        member_id,
        key,
    }
}

fn operation(id: &str, date: &str, amount: &str, kind: &str, description: &str) -> Value {
    json!({"externalId": id, "date": date, "description": description, "amount": amount, "type": kind})
}

/// A club wallet worth 320.50 with the operations given.
fn wallet(operations: Value) -> Value {
    envelope(json!([{
        "id": "wallet", "name": "My Club wallet", "type": "CHECKING", "currency": "EUR",
        "balance": "320.50", "transactions": operations,
    }]))
}

/// Pushes the wallet and answers its account id and what became of its operations.
async fn push_wallet(f: &Fixture, operations: Value) -> (i64, Value) {
    let (status, answer) = push(&f.app, &f.key, &wallet(operations)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let account = &answer["accounts"][0];
    (
        account["accountId"].as_i64().unwrap(),
        account["transactions"].clone(),
    )
}

async fn rows(app: &TestApp, account_id: i64) -> Vec<Transaction> {
    transactions::find_synced_by_account(&app.state.db, account_id, None)
        .await
        .unwrap()
}

/// The slug of the category a row carries.
async fn slug(app: &TestApp, row: &Transaction) -> Option<String> {
    let id = row.category_id?;
    picsou::db::query_scalar("SELECT slug FROM category WHERE id = $1")
        .bind(id)
        .fetch_one(&app.state.db)
        .await
        .unwrap()
}

fn history() -> Value {
    json!([
        operation(
            "op-1",
            "2026-01-05",
            "5000.00",
            "TRANSFER",
            "Top-up by transfer"
        ),
        operation(
            "op-2",
            "2026-01-06",
            "-5000.00",
            "INVESTMENT",
            "Subscription Northwind Energy"
        ),
        operation(
            "op-3",
            "2026-01-10",
            "320.50",
            "INTEREST",
            "Distribution Acme Robotics"
        ),
        operation("op-4", "2026-01-10", "-55.30", "TAX", "Withholding"),
        operation("op-5", "2026-01-12", "-12.00", "FEE", "Account fee"),
        operation("op-6", "2026-01-13", "67.30", "OTHER", "Welcome bonus"),
    ])
}

#[tokio::test]
async fn operations_are_booked_once_and_each_type_counts_as_it_says() {
    let f = fixture().await;
    let (id, counts) = push_wallet(&f, history()).await;
    assert_eq!(
        counts,
        json!({"created": 6, "updated": 0, "unchanged": 0, "skippedLinked": 0})
    );
    let stored = rows(&f.app, id).await;
    let mut seen = Vec::new();
    for row in &stored {
        seen.push((
            row.external_id.clone().unwrap(),
            row.tx_type.map(|t| t.as_str()),
            row.budget_neutral,
            slug(&f.app, row).await,
        ));
    }
    let transfer = Some("virement-interne".to_owned());
    let income = Some("revenus-capital".to_owned());
    assert_eq!(
        seen,
        [
            ("op-1".to_owned(), None, false, transfer.clone()),
            // Cash to a position of the same source: out of the budget, never paired.
            ("op-2".to_owned(), None, true, transfer),
            ("op-3".to_owned(), Some("INTEREST"), false, income),
            (
                "op-4".to_owned(),
                Some("FEE"),
                false,
                Some("impots".to_owned())
            ),
            ("op-5".to_owned(), Some("FEE"), false, None),
            ("op-6".to_owned(), None, false, None),
        ]
    );
    assert!(stored.iter().all(|row| !row.is_manual));

    // Sent again, nothing moves; the day's point is the pushed balance, and no past day is
    // drawn from the operations.
    let (_, counts) = push_wallet(&f, history()).await;
    assert_eq!(
        counts,
        json!({"created": 0, "updated": 0, "unchanged": 6, "skippedLinked": 0})
    );
    assert_eq!(rows(&f.app, id).await, stored);
    assert_eq!(points(&f.app, id).await, [(d("320.5"), d("320.5"))]);
}

#[tokio::test]
async fn an_operation_sent_again_with_other_figures_is_corrected_in_place() {
    let f = fixture().await;
    let first = json!([
        operation("op-1", "2026-01-12", "-40.00", "OTHER", "Club dinner"),
        operation("op-2", "2026-01-13", "-12.00", "FEE", "Account fee"),
    ]);
    let (id, _) = push_wallet(&f, first).await;
    let before = rows(&f.app, id).await;
    // The member files the dinner by hand.
    let created = f
        .alice
        .post("/api/categories")
        .json(&json!({"name": "Outings", "kind": "EXPENSE"}))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let chosen = created.json()["id"].as_i64().unwrap();
    picsou::db::query(
        "UPDATE \"transaction\" SET category_id = $2, category_manual = true WHERE id = $1",
    )
    .bind(before[0].id)
    .bind(chosen)
    .execute(&f.app.state.db)
    .await
    .unwrap();

    let corrected = json!([
        operation(
            "op-1",
            "2026-01-14",
            "-45.00",
            "FEE",
            "Club dinner (corrected)"
        ),
        operation("op-2", "2026-01-13", "-12.00", "TAX", "Account fee"),
    ]);
    let (_, counts) = push_wallet(&f, corrected).await;
    assert_eq!(
        counts,
        json!({"created": 0, "updated": 2, "unchanged": 0, "skippedLinked": 0})
    );
    let after = rows(&f.app, id).await;
    assert_eq!(after.len(), 2, "corrected, never booked twice");
    let dinner = &after[0];
    assert_eq!(dinner.id, before[0].id);
    assert_eq!(
        (
            dinner.date.to_string().as_str(),
            dinner.amount,
            dinner.description.as_str()
        ),
        ("2026-01-14", d("-45"), "Club dinner (corrected)")
    );
    // The category the member chose follows nothing, not even a new type.
    assert_eq!(
        (dinner.category_id, dinner.category_manual),
        (Some(chosen), true)
    );
    // An automatic one follows the type.
    assert_eq!(slug(&f.app, &after[1]).await.as_deref(), Some("impots"));
}

#[tokio::test]
async fn an_operation_a_peer_loan_is_built_on_keeps_its_figures() {
    let f = fixture().await;
    let first = json!([
        operation(
            "op-1",
            "2026-01-12",
            "200.00",
            "OTHER",
            "Repayment from a friend"
        ),
        operation("op-2", "2026-01-13", "-12.00", "FEE", "Account fee"),
    ]);
    let (id, _) = push_wallet(&f, first).await;
    let before = rows(&f.app, id).await;
    let loan = accounts::insert(
        &f.app.state.db,
        &NewAccount::new(f.member_id, "Loan to a friend", AccountType::PeerLoan),
        epoch(),
    )
    .await
    .unwrap();
    picsou::db::query(
        "INSERT INTO peer_loan_repayment (account_id, paid_on, amount, kind, cash_transaction_id) \
         VALUES ($1, '2026-01-12', 200, 'PRINCIPAL', $2)",
    )
    .bind(loan.id)
    .bind(before[0].id)
    .execute(&f.app.state.db)
    .await
    .unwrap();

    let changed = json!([
        operation(
            "op-1",
            "2026-01-12",
            "180.00",
            "OTHER",
            "Repayment from a friend"
        ),
        operation("op-2", "2026-01-13", "-15.00", "FEE", "Account fee"),
    ]);
    let (_, counts) = push_wallet(&f, changed).await;
    // The linked one is said, not changed; the other one is corrected all the same.
    assert_eq!(
        counts,
        json!({"created": 0, "updated": 1, "unchanged": 0, "skippedLinked": 1})
    );
    let after = rows(&f.app, id).await;
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1].amount, d("-15"));
}

#[tokio::test]
async fn a_transfer_that_moves_frees_its_other_leg_and_pairs_again_when_it_matches() {
    let f = fixture().await;
    // The bank's side of the top-up, on another account of the member.
    let bank = accounts::insert(
        &f.app.state.db,
        &NewAccount::new(f.member_id, "Courant", AccountType::Checking),
        epoch(),
    )
    .await
    .unwrap();
    let debit = NewTransaction::new(
        bank.id,
        "2026-01-05".parse().unwrap(),
        "VIR MY CLUB",
        d("-5000"),
    );
    transactions::insert(&f.app.state.db, &debit, epoch())
        .await
        .unwrap();
    let other_leg = || async { slug(&f.app, &rows(&f.app, bank.id).await[0]).await };
    let top_up = |amount: &str| json!([operation("op-1", "2026-01-05", amount, "OTHER", "Top-up")]);

    let (id, _) = push_wallet(&f, top_up("5000.00")).await;
    let transfer = Some("virement-interne".to_owned());
    assert_eq!(other_leg().await, transfer, "paired after the import");
    assert_eq!(slug(&f.app, &rows(&f.app, id).await[0]).await, transfer);

    // The source corrects the amount: the bank's debit has no counterpart any more.
    push_wallet(&f, top_up("4000.00")).await;
    assert_eq!(other_leg().await, None);
    assert_eq!(slug(&f.app, &rows(&f.app, id).await[0]).await, None);

    // Corrected back, both legs are a transfer again.
    push_wallet(&f, top_up("5000.00")).await;
    assert_eq!(other_leg().await, transfer);
    assert_eq!(slug(&f.app, &rows(&f.app, id).await[0]).await, transfer);
}

#[tokio::test]
async fn operations_need_their_own_scope() {
    let f = fixture().await;
    let user_id: i64 = picsou::db::query_scalar("SELECT id FROM app_user WHERE member_id = $1")
        .bind(f.member_id)
        .fetch_one(&f.app.state.db)
        .await
        .unwrap();
    picsou::db::query("DELETE FROM access_key")
        .execute(&f.app.state.db)
        .await
        .unwrap();
    let accounts_only = f.app.create_access_key(user_id, &["accounts:write"]).await;
    let (status, _) = push(&f.app, &accounts_only, &wallet(history())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        accounts::find_all_by_member(&f.app.state.db, f.member_id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_operation_outside_the_contract_names_its_field() {
    let f = fixture().await;
    let good = || operation("op-1", "2026-01-05", "10.00", "OTHER", "Top-up");
    let with = |field: &str, value: Value| {
        let mut operation = good();
        operation[field] = value;
        wallet(json!([operation]))
    };
    let without_type = {
        let mut operation = good();
        operation.as_object_mut().unwrap().remove("type");
        wallet(json!([operation]))
    };
    let on_a_portfolio = envelope(json!([{
        "id": "portfolio", "name": "Portfolio", "type": "BROKERAGE", "currency": "EUR",
        "balance": "0", "holdings": [], "transactions": [good()],
    }]));
    let on_another_type = envelope(json!([{
        "id": "other", "name": "Other", "type": "OTHER", "currency": "EUR",
        "balance": "0", "transactions": [good()],
    }]));
    let operation_path = "snapshot.accounts[0].transactions[0]";
    let cases = [
        (
            with("type", json!("CARD")),
            format!("{operation_path}.type"),
            "must be one of",
        ),
        // A trade is an operation of the account that holds the position.
        (
            with("type", json!("BUY")),
            format!("{operation_path}.type"),
            "holds positions",
        ),
        (
            without_type,
            operation_path.to_owned(),
            "missing field `type`",
        ),
        (
            with("amount", json!("0")),
            format!("{operation_path}.amount"),
            "zero",
        ),
        (
            with("externalId", json!("op 1")),
            format!("{operation_path}.externalId"),
            "ASCII",
        ),
        (
            with("description", json!(" ")),
            format!("{operation_path}.description"),
            "printable",
        ),
        (
            with("date", json!("1800-01-01")),
            format!("{operation_path}.date"),
            "between",
        ),
        (
            with("quantity", json!("2")),
            format!("{operation_path}.quantity"),
            "BUY or SELL",
        ),
        (
            with("pending", json!(true)),
            format!("{operation_path}.pending"),
            "unknown field",
        ),
        (
            wallet(json!([good(), good()])),
            "snapshot.accounts[0].transactions[1].externalId".to_owned(),
            "unique",
        ),
        (
            on_a_portfolio,
            format!("{operation_path}.type"),
            "BUY or SELL",
        ),
        (
            on_another_type,
            "snapshot.accounts[0].transactions".to_owned(),
            "CHECKING or SAVINGS",
        ),
    ];
    for (body, field, word) in cases {
        let (status, answer) = push(&f.app, &f.key, &body).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {answer}"
        );
        let message = answer["errors"][&field].as_str().unwrap_or_default();
        assert!(message.contains(word), "{field}: {answer}");
    }
}

fn trade(id: &str, kind: &str, amount: &str, extra: Value) -> Value {
    let mut trade = operation(id, "2026-02-02", amount, kind, "Order");
    trade
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    trade
}

/// A portfolio of one listed line worth 1000, with the trades given.
fn portfolio(trades: Value) -> Value {
    envelope(json!([{
        "id": "portfolio", "name": "My Club portfolio", "type": "BROKERAGE", "currency": "EUR",
        "balance": "1000.00",
        "holdings": [{ "id": "line-1", "name": "Northwind Energy", "isin": "FR0019990001",
            "quantity": "10", "value": "1000.00" }],
        "transactions": trades,
    }]))
}

fn trades() -> Value {
    json!([
        trade(
            "t-1",
            "BUY",
            "-902.00",
            json!({
                "holdingId": "line-1", "quantity": "10", "unitPrice": "90", "fees": "2"
            })
        ),
        // Sold out since: the snapshot lists the position no more, the trade names it itself.
        trade(
            "t-2",
            "SELL",
            "500.00",
            json!({
                "holdingId": "line-0", "name": "Acme Robotics (Series A)", "quantity": "5",
                "unitPrice": "100"
            })
        ),
    ])
}

#[tokio::test]
async fn a_trade_is_filed_under_its_position_and_changes_no_line() {
    let f = fixture().await;
    let (status, answer) = push(&f.app, &f.key, &portfolio(trades())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let id = answer["accounts"][0]["accountId"].as_i64().unwrap();
    assert_eq!(
        answer["accounts"][0]["transactions"],
        json!({"created": 2, "updated": 0, "unchanged": 0, "skippedLinked": 0})
    );

    let stored = rows(&f.app, id).await;
    let of = |external: &str| {
        stored
            .iter()
            .find(|row| row.external_id.as_deref() == Some(external))
            .unwrap()
    };
    let buy = of("t-1");
    assert_eq!(buy.tx_type, Some(TransactionType::Buy));
    // The position's own key and name: the trade gave neither.
    assert_eq!(buy.ticker.as_deref(), Some("FR0019990001"));
    assert_eq!(buy.name.as_deref(), Some("Northwind Energy"));
    assert_eq!(
        (buy.amount, buy.quantity, buy.price_per_unit, buy.fees),
        (d("-902"), Some(d("10")), Some(d("90")), Some(d("2")))
    );
    let sell = of("t-2");
    assert_eq!(sell.tx_type, Some(TransactionType::Sell));
    assert!(sell.ticker.as_deref().unwrap().starts_with("UNLISTED-"));
    assert_eq!(sell.name.as_deref(), Some("Acme Robotics (Series A)"));
    assert_eq!((sell.quantity, sell.fees), (Some(d("5")), None));
    // Out of the budget, and no rule of the member files a trade.
    for row in [buy, sell] {
        assert!(row.budget_neutral && !row.is_manual);
        assert_eq!(row.category_id, None);
    }
    // The lines are the snapshot's own: ten units, whatever the trades add up to.
    let lines: Vec<(String, rust_decimal::Decimal)> =
        picsou::db::query_as("SELECT ticker, quantity FROM account_holding WHERE account_id = $1")
            .bind(id)
            .fetch_all(&f.app.state.db)
            .await
            .unwrap();
    assert_eq!(lines, vec![("FR0019990001".to_owned(), d("10"))]);

    // Sent again as it was, then with another quantity: corrected in place, never doubled.
    let (_, again) = push(&f.app, &f.key, &portfolio(trades())).await;
    assert_eq!(again["accounts"][0]["transactions"]["unchanged"], 2);
    let mut corrected = trades();
    corrected[1]["quantity"] = json!("4");
    corrected[1]["unitPrice"] = json!("125");
    let (_, after) = push(&f.app, &f.key, &portfolio(corrected)).await;
    assert_eq!(
        after["accounts"][0]["transactions"],
        json!({"created": 0, "updated": 1, "unchanged": 1, "skippedLinked": 0})
    );
    let stored = rows(&f.app, id).await;
    assert_eq!(stored.len(), 2);
    let sell = stored
        .iter()
        .find(|row| row.external_id.as_deref() == Some("t-2"))
        .unwrap();
    assert_eq!(
        (sell.quantity, sell.price_per_unit),
        (Some(d("4")), Some(d("125")))
    );
}

#[tokio::test]
async fn a_trade_outside_the_contract_names_its_field() {
    let f = fixture().await;
    let good = || {
        trade(
            "t-1",
            "BUY",
            "-900.00",
            json!({"holdingId": "line-1", "quantity": "10", "unitPrice": "90"}),
        )
    };
    let with = |field: &str, value: Value| {
        let mut trade = good();
        trade[field] = value;
        portfolio(json!([trade]))
    };
    let without = |field: &str| {
        let mut trade = good();
        trade.as_object_mut().unwrap().remove(field);
        portfolio(json!([trade]))
    };
    let path = "snapshot.accounts[0].transactions[0]";
    let cases = [
        (without("holdingId"), "holdingId", "required"),
        (without("quantity"), "quantity", "required"),
        (without("unitPrice"), "unitPrice", "required"),
        (with("quantity", json!("0")), "quantity", "zero"),
        (with("quantity", json!("-1")), "quantity", "greater than"),
        (with("fees", json!("-1")), "fees", "greater than"),
        (
            with("amount", json!("900.00")),
            "amount",
            "negative on a BUY",
        ),
        (with("type", json!("SELL")), "amount", "positive on a SELL"),
        (with("isin", json!("FR0019990002")), "isin", "position"),
        (with("ticker", json!("NWE.PA")), "ticker", "position"),
        (with("isin", json!("nope")), "isin", "12-character"),
        (with("type", json!("DIVIDEND")), "type", "BUY or SELL"),
    ];
    for (body, field, word) in cases {
        let (status, answer) = push(&f.app, &f.key, &body).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {answer}"
        );
        let message = answer["errors"][format!("{path}.{field}")]
            .as_str()
            .unwrap_or_default();
        assert!(message.contains(word), "{field}: {answer}");
    }
}
