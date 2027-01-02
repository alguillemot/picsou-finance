//! What follows a sync or an import once its transactions are committed, whichever connector or
//! file they came from. Every path that stores imported transactions ends in `run`:
//! `tests/integration/foundation/after_import.rs` finds a module that does not.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, Utc};

use crate::AppState;
use crate::budget::{detection, repo};
use crate::connectors::external::manifest::SYNC_CAP;
use crate::connectors::sidecar::jobs::{Pool, Running};
use crate::error::AppResult;
use crate::ledger::transfers;

/// One worker for the instance: nobody waits for these detections, so they run one at a time. The
/// ones a member asks for are not in this queue.
const EXECUTOR: &str = "recurring-detection";

/// How long a detection waits for the bank syncs under way: one may never end. Longer than the
/// slowest sync allowed, an external connector's, with five minutes to write what it read.
const OTHER_SYNCS: Duration = Duration::from_secs(SYNC_CAP as u64 + 300);

/// The day of each member's last successful detection and the payments it read. The day counts too:
/// a series ends without a new payment. Lost on a restart, so the first import that follows always
/// detects, which makes up for a detection it cut short.
type Detected = Mutex<HashMap<i64, (NaiveDate, u64)>>;

/// Dividends, PayPal copies and transfer pairing, then recurring detection, which leaves the paired
/// transfers out. `started` is read before the first row is written. Never fails the import.
pub async fn run(state: &AppState, member_id: i64, started: DateTime<Utc>) {
    let state = state.clone();
    // A task of its own: the server drops a request whose client is gone, and once dropped here, no
    // later sync would pair the old transfers of a file.
    let follow_up = tokio::spawn(async move {
        transfers::after_import(
            &state.db,
            &*state.ledger.dividends,
            member_id,
            started,
            state.clock.today(),
            state.clock.now(),
        )
        .await;
        detect_recurring(&state, member_id);
    });
    if let Err(e) = follow_up.await {
        tracing::error!("What follows an import stopped for member {member_id}: {e}");
    }
}

/// Held by a sync that its caller awaits, from before it asks the bank until its rows are stored. No
/// executor counts such a sync: the detections, which wait for the others, would not see it.
pub fn under_way(state: &AppState) -> Running {
    state.connectors.jobs.under_way("awaited-sync")
}

/// Queues a detection of the member's recurring payments and returns at once: the caller neither
/// waits for it nor learns that it failed. The job does nothing when the payments are those of the
/// last one of the day, so a sync may end here whatever it stored. An import calls `run`: this alone
/// would leave its transfers among the payments. Public for the tests of the detection.
pub fn detect_recurring(state: &AppState, member_id: i64) {
    let deadline = tokio::time::Instant::now() + OTHER_SYNCS;
    let job = {
        let state = state.clone();
        async move {
            // The transfers whose other side another bank is still to bring would pass for payments.
            let others = state.connectors.jobs.wait_for_others(EXECUTOR);
            let _ = tokio::time::timeout_at(deadline, others).await;
            if let Err(e) = detect_changed(&state, member_id).await {
                tracing::warn!("Recurring detection skipped for member {member_id}: {e}");
            }
        }
    };
    let jobs = &state.connectors.jobs;
    if let Err(e) = jobs.submit(EXECUTOR, Pool::SINGLE_WORKER, job) {
        tracing::warn!("Recurring detection skipped for member {member_id}: {e}");
    }
}

async fn detect_changed(state: &AppState, member_id: i64) -> AppResult<()> {
    let detected = state.connectors.jobs.local::<Detected>(EXECUTOR);
    let today = state.clock.today();
    // Read first: a payment stored while the detection runs is then new to the next one.
    let current = (today, payments(state, member_id, today).await?);
    let known = detected
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&member_id)
        .copied();
    if known == Some(current) {
        return Ok(());
    }
    detection::detect(state, member_id, today).await?;
    detected
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(member_id, current);
    Ok(())
}

/// A hash of what a detection would read, which changes when a payment is corrected or retyped in place
/// and when a missing exchange rate comes back, as well as with a new payment.
async fn payments(state: &AppState, member_id: i64, today: NaiveDate) -> AppResult<u64> {
    let from = today - Days::new(detection::YEARLY_LOOKBACK_DAYS);
    let rows = repo::member_between(&state.db, member_id, from, today).await?;
    let mut hasher = DefaultHasher::new();
    for t in &rows {
        (t.id, t.date, t.amount, &t.native_currency, t.category_id).hash(&mut hasher);
        (&t.description, &t.counterparty, &t.merchant_label).hash(&mut hasher);
        t.tx_type.map(|kind| kind.as_str()).hash(&mut hasher);
    }
    // The ids alone: a rate that moves is no news.
    for t in repo::known_in_eur(&*state.ledger.prices, today, rows).await {
        t.id.hash(&mut hasher);
    }
    Ok(hasher.finish())
}
