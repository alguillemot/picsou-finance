//! Recurring detection after each Enable Banking path that stores transactions.

use std::collections::HashSet;

use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{AccountType, NewTransaction};
use picsou::ledger::sidecar::SyncStatus;
use picsou::ledger::{categorize, transactions};
use picsou::sync::enable_banking::requisitions::RequisitionStatus;
use picsou::sync::member_sync;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::support::{Bank, bank, empty_catalog, requisition, session};
use crate::connectors::support::{awaited_sync, series};

pub(super) const INSTITUTION: &str = "Banque::FR::personal";
const MONTHLY: [&str; 3] = ["2025-11-05", "2025-12-05", "2026-01-05"];

/// Session `sess-1`, whose account pays `amount` every month under these labels.
async fn pays_monthly(b: &Bank, amount: &str, labels: [&str; 3]) {
    let iban = "FR7630006000011234567890189";
    session(&b.server, "sess-1", "uid-1", iban, "100.00").await;
    let rows: Vec<Value> = MONTHLY
        .iter()
        .zip(labels)
        .map(|(date, label)| {
            json!({
                "entry_reference": date, "status": "BOOK", "booking_date": date,
                "transaction_amount": {"amount": amount, "currency": "EUR"},
                "credit_debit_indicator": "DBIT", "remittance_information": [label],
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/accounts/uid-1/transactions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"transactions": rows})))
        .mount(&b.server)
        .await;
    empty_catalog(&b.server).await;
}

/// The callback of a new connection, which the bank answers with `exchanged`.
pub(super) async fn complete(b: &Bank, exchanged: ResponseTemplate) {
    let created = RequisitionStatus::Created;
    let nonce = Some("nonce-1");
    requisition(&b.app, b.member_id, "auth-1", INSTITUTION, created, nonce).await;
    Mock::given(method("POST"))
        .and(path("/sessions"))
        .respond_with(exchanged)
        .mount(&b.server)
        .await;
    let request = b.admin.post("/api/sync/complete");
    let request = request.json(&json!({"code": "code-1", "state": "nonce-1"}));
    let (response, waited_for) = awaited_sync(&b.app, request.send()).await;
    assert_eq!(response.status, 200, "{}", response.text());
    assert!(waited_for);
}

#[tokio::test]
async fn a_first_connection_finds_the_series() {
    let b = bank().await;
    pays_monthly(&b, "-10.00", ["SPOTIFY"; 3]).await;
    let exchanged = json!({"session_id": "sess-1"});
    complete(&b, ResponseTemplate::new(200).set_body_json(exchanged)).await;
    assert_eq!(series(&b.app, &b.admin).await, ["SPOTIFY"]);
}

#[tokio::test]
async fn a_replayed_callback_finds_the_series() {
    let b = bank().await;
    pays_monthly(&b, "-10.00", ["SPOTIFY"; 3]).await;
    let linked = RequisitionStatus::Linked;
    requisition(&b.app, b.member_id, "sess-1", INSTITUTION, linked, None).await;
    let spent = "{\"error\":\"ALREADY_AUTHORIZED\"}";
    complete(&b, ResponseTemplate::new(422).set_body_string(spent)).await;
    assert_eq!(series(&b.app, &b.admin).await, ["SPOTIFY"]);
}

#[tokio::test]
async fn a_manual_retry_finds_the_series() {
    let b = bank().await;
    pays_monthly(&b, "-10.00", ["SPOTIFY"; 3]).await;
    let failed = RequisitionStatus::Failed;
    let id = requisition(&b.app, b.member_id, "sess-1", INSTITUTION, failed, None).await;
    let retry = b.admin.post(&format!("/api/sync/{id}/retry"));
    let (retried, waited_for) = awaited_sync(&b.app, retry.send()).await;
    assert_eq!(retried.status, 200, "{}", retried.text());
    assert!(waited_for);
    assert_eq!(series(&b.app, &b.admin).await, ["SPOTIFY"]);
}

/// Transfers to the member's savings account, whose incoming leg was filed as an income: only their
/// pairing tells that the outgoing one is no payment, and nothing takes back a series once found.
async fn the_member_sync_leaves_transfers_out(status: RequisitionStatus, source: &str) {
    let b = bank().await;
    let (db, now) = (&b.app.state.db, b.app.state.clock.now());
    let salary = categorize::categories_by_slug(db, b.member_id, now)
        .await
        .unwrap()
        .remove("salaire")
        .unwrap();
    let savings = NewAccount::new(b.member_id, "Livret", AccountType::Savings);
    let savings = accounts::insert(db, &savings, now).await.unwrap();
    for date in MONTHLY {
        let date = date.parse().unwrap();
        let mut credit =
            NewTransaction::new(savings.id, date, "VIREMENT RECU", "150".parse().unwrap());
        credit.category_id = Some(salary.id);
        transactions::insert(db, &credit, now).await.unwrap();
    }
    let labels = [
        "VIR SEPA JANE DOE REF A0B",
        "VIR SEPA JANE DOE REF A1B",
        "VIR SEPA JANE DOE REF A2B",
    ];
    pays_monthly(&b, "-150.00", labels).await;
    requisition(&b.app, b.member_id, "sess-1", INSTITUTION, status, None).await;
    // Past the pause between two retries of a failed connection.
    picsou::db::query("UPDATE requisition SET updated_at = '2026-01-01T00:00:00Z'")
        .execute(db)
        .await
        .unwrap();

    let only = HashSet::from([source.to_owned()]);
    let results = member_sync::resync_for_user(&b.app.state, b.member_id, Some(&only)).await;
    assert_eq!(results[0].status, SyncStatus::Synced, "{results:?}");

    let found = series(&b.app, &b.admin).await;
    // Transfers under one steady label are a series of their own.
    assert_eq!(found, ["VIREMENT RECU"]);
}

#[tokio::test]
async fn the_member_sync_pairs_the_transfers_of_a_linked_bank_before_it_detects() {
    the_member_sync_leaves_transfers_out(RequisitionStatus::Linked, "enable-banking").await;
}

#[tokio::test]
async fn the_member_sync_pairs_the_transfers_of_a_retried_bank_before_it_detects() {
    the_member_sync_leaves_transfers_out(RequisitionStatus::Failed, "enable-banking-retry").await;
}
