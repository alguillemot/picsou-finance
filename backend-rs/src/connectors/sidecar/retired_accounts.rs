//! The passage from one account per loan (or contract) to a single account with a line each: the
//! accounts earlier imports of a platform wrote are migrated into the one that replaces them, in
//! the import's transaction, then deleted for good. Shared by the crowdfunding connectors
//! (La Première Brique, Bricks).

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::error::JobResult;
use super::template::error;
use crate::AppState;
use crate::db::DbHandle;
use crate::ledger::model::{Account, AccountType};
use crate::ledger::sidecar::SidecarErrorCode;
use crate::ledger::{accounts, purchase_history, snapshots};

/// Before any account a connector wrote: where the old accounts' history is read from.
const HISTORY_START: NaiveDate = NaiveDate::from_ymd_opt(2000, 1, 1).expect("a valid date");

/// The accounts a connector no longer writes, and the one that replaces them.
pub struct RetiredAccounts {
    /// The platform's name, for the logs.
    pub provider: &'static str,
    /// What the external ids of the old accounts start with.
    pub prefixes: &'static [&'static str],
    /// The external id of the account that replaces them.
    pub into: &'static str,
}

/// The old accounts one import migrates.
pub struct Migration<'a> {
    pub accounts: &'a [Account],
    /// The ids of those that still hold money.
    pub held: HashSet<i64>,
    /// Whether this import created the account that replaces them.
    pub first: bool,
    /// Whether all the money in the new account was in the old ones. When not, a goal that
    /// counted the old ones would count money it never did.
    pub covers_all: bool,
    /// Whether the past of every old account is copied. When not, only that of the accounts hidden
    /// as the new one is: the curve the member saw stays the same, and the rest is lost.
    pub keep_hidden_past: bool,
}

impl RetiredAccounts {
    /// The member's live old accounts, found by their external id: the provider label is the
    /// member's to edit. One the member turned manual, or retyped, is theirs: it is neither
    /// migrated nor deleted, with what its type carries (loan terms, a loan to a relative's
    /// settlement account, a liability).
    pub async fn find(&self, conn: &mut DbHandle<'_>, member_id: i64) -> JobResult<Vec<Account>> {
        let mut found = Vec::new();
        for prefix in self.prefixes {
            found.extend(
                accounts::find_all_by_member_and_external_id_prefix(&mut *conn, member_id, prefix)
                    .await?
                    .into_iter()
                    .filter(|a| !a.is_manual && a.account_type == AccountType::Crowdfunding),
            );
        }
        found.sort_by_key(|a| a.id);
        Ok(found)
    }

    /// Migrates the old accounts into the one that replaces them: their history first, then the
    /// goals they counted in, then they are deleted for good (no restore that would count them
    /// next to the new account). The history is copied once, by the import that creates the new
    /// account, for the accounts [`Migration::keep_hidden_past`] says. One point a day, from their
    /// first point to yesterday: each day is the sum of every copied account's latest value on or
    /// before it, as `/history` carries values forward, with the amount invested equal to the
    /// value, as they were written. The new account was created by this import, so no day of it is
    /// written yet but today's, which the sync writes. The DELETE that ends the migration only
    /// removes an account whose type and manual flag are as they were read, else the import fails:
    /// a caller that reads them without a row lock is safe. All of it runs in the import's
    /// transaction: an error leaves the old accounts as they were.
    pub async fn migrate(
        &self,
        state: &AppState,
        conn: &mut DbHandle<'_>,
        member_id: i64,
        migration: Migration<'_>,
    ) -> JobResult<()> {
        let Migration {
            accounts: retired,
            held,
            first,
            covers_all,
            keep_hidden_past,
        } = migration;
        if retired.is_empty() {
            return Ok(());
        }
        let provider = self.provider;
        let Some(target) =
            accounts::find_by_external_id_and_member(&mut *conn, self.into, member_id)
                .await?
                .filter(|a| !a.is_manual)
        else {
            // The member deleted the new account, or took it over (manual): nothing to migrate
            // into; the old ones stay as they are.
            tracing::info!(
                "{provider} left {} old accounts: the account replacing them is gone or kept by \
                 hand (member={member_id})",
                retired.len()
            );
            return Ok(());
        };
        // Only the import that creates the new account copies history: an old account that shows
        // up later (one the member deleted before the migration, then restored) was in no curve the
        // member saw, and its days are the new account's already. A past
        // left out here goes with its account.
        let copied_ids: Vec<i64> = retired
            .iter()
            .filter(|a| first && (keep_hidden_past || a.hidden == target.hidden))
            .map(|a| a.id)
            .collect();
        // The past Picsou drew for a property or a loan is the price or the debt the member typed
        // while the account had that type, not what the contract was worth.
        for id in &copied_ids {
            purchase_history::forget(&mut *conn, *id).await?;
        }
        let yesterday = state.clock.today() - chrono::Days::new(1);
        let mut rows = snapshots::forward_fill_data(&mut *conn, HISTORY_START, Some(&copied_ids))
            .await?
            .into_iter()
            .filter(|r| r.date <= yesterday)
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| r.date);
        let now = state.clock.now();
        if let Some(first) = rows.first().map(|r| r.date) {
            let mut latest: HashMap<i64, Decimal> = HashMap::new();
            let mut pending = rows.iter().peekable();
            let mut day = first;
            while day <= yesterday {
                while let Some(row) = pending.next_if(|r| r.date <= day) {
                    latest.insert(row.account_id, row.balance);
                }
                let value: Decimal = latest.values().copied().sum();
                snapshots::insert_if_absent(
                    &mut *conn,
                    &snapshots::NewSnapshot::derived(target.id, day, value, value),
                    now,
                )
                .await?;
                day = day + chrono::Days::new(1);
            }
        }
        // A goal that counted every old account holding money counts the new account: the same
        // money (an old account at 0, a repaid one, adds nothing either way). One that counted only
        // some of them loses the platform rather than count all of it, which could be many
        // times what it counted; the member adds the new account back if they want it. Only on the
        // import that creates the new account: an old account restored later counted alone. Each
        // link is moved in one statement, so a goal the member took it out of meanwhile stays out.
        let ids: Vec<i64> = retired.iter().map(|a| a.id).collect();
        let funded: Vec<i64> = retired
            .iter()
            .filter(|a| held.contains(&a.id))
            .map(|a| a.id)
            .collect();
        let linked: i64 = crate::db::query_scalar(
            "SELECT COUNT(DISTINCT goal_id) FROM goal_account WHERE account_id = ANY($1)",
        )
        .bind(&ids)
        .fetch_one(&mut *conn)
        .await?;
        let mut goals = 0;
        // With no old account holding money, every goal counted the same 0: all carry over, while the
        // new account holds 0 too; holding money (money lent since), none does, as with "some".
        let carry = first && covers_all && (!funded.is_empty() || target.current_balance.is_zero());
        if carry {
            for account in retired {
                let all = if funded.is_empty() {
                    ""
                } else {
                    "AND goal_id IN (SELECT goal_id FROM goal_account WHERE account_id = ANY($3) \
                     GROUP BY goal_id HAVING COUNT(*) = $4)"
                };
                let sql = format!(
                    "UPDATE goal_account SET account_id = $1 WHERE account_id = $2 {all} \
                     AND goal_id NOT IN (SELECT goal_id FROM goal_account WHERE account_id = $1)"
                );
                let mut query = crate::db::query(&sql).bind(target.id).bind(account.id);
                if !funded.is_empty() {
                    query = query
                        .bind(&funded)
                        .bind(i64::try_from(funded.len()).unwrap_or(i64::MAX));
                }
                goals += query.execute(&mut *conn).await?.rows_affected();
            }
        }
        let dropped = u64::try_from(linked).unwrap_or(0).saturating_sub(goals);
        if dropped > 0 && first {
            tracing::warn!(
                "{provider} left {dropped} goals that did not count all the money it now holds \
                 (member={member_id})"
            );
        } else if dropped > 0 {
            tracing::warn!(
                "{provider} left {dropped} goals that counted an old account restored after the \
                 migration (member={member_id})"
            );
        }
        // What the member typed on an old account moves to the new account: a crowdfunding account
        // like it, whose balance no transaction moves, so they stay recorded and change nothing, as
        // before. One whose external id the new account already holds is the same line twice: it
        // stays, and goes with the old account.
        let mut moved = 0;
        for account in retired {
            // From a hidden account, they counted in no budget: they arrive budget-neutral, so they
            // stay out of it whether the new account is hidden now or later shown.
            moved += crate::db::query(
                "UPDATE transaction SET account_id = $1, budget_neutral = (budget_neutral OR $3) \
                 WHERE account_id = $2 \
                 AND (external_id IS NULL OR external_id NOT IN (SELECT external_id FROM transaction \
                 WHERE account_id = $1 AND external_id IS NOT NULL))",
            )
            .bind(target.id)
            .bind(account.id)
            .bind(account.hidden)
            .execute(&mut *conn)
            .await?
            .rows_affected();
            // Only as it was read: an account turned manual, retyped or given another external id
            // since is the member's; the import then fails and rolls back rather than
            // leave the account counted twice.
            let deleted = crate::db::query(
                "DELETE FROM account WHERE id = $1 AND member_id = $2 AND is_manual = $5 \
                 AND external_account_id = $3 AND type::text = $4 AND deleted_at IS NULL",
            )
            .bind(account.id)
            .bind(member_id)
            .bind(account.external_account_id.as_deref())
            .bind(account.account_type.as_str())
            .bind(account.is_manual)
            .execute(&mut *conn)
            .await?
            .rows_affected();
            if deleted == 0 {
                return Err(error(
                    SidecarErrorCode::InvalidData,
                    format!("An old {provider} account changed during the import"),
                )
                .into());
            }
        }
        tracing::info!(
            "{provider} migrated {} old accounts into the one replacing them \
             (member={member_id}; goals carried={}; transactions moved={moved})",
            retired.len(),
            goals
        );
        Ok(())
    }
}

/// The new account stays hidden when every one of `deciding`, old accounts it replaces, was: the
/// member had chosen not to see the platform. Only on the import that creates it. (A crowdfunding
/// account takes no ownership shares, so there are none to carry over.)
pub async fn inherit_hidden(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    mut account: Account,
    deciding: &[&Account],
) -> JobResult<()> {
    if !deciding.is_empty() && deciding.iter().all(|a| a.hidden) {
        account.hidden = true;
        accounts::update(&mut *conn, &account, state.clock.now()).await?;
    }
    Ok(())
}
