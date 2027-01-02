//! The login and password a member asked Picsou to remember (`sidecar_session.encrypted_credentials`),
//! and the count that bounds how often a stored password is sent again. A bank that cannot say
//! "wrong password" only stops answering: after [`MAX_UNANSWERED`] such attempts in a row the
//! password is forgotten, so a changed one cannot lock the account. The login stays: it did sign in
//! once, and the member only has the password to type.

use std::fmt;

use serde_json::{Map, Value};
use zeroize::{Zeroize, Zeroizing};

use super::error::{PasswordFate, SyncError};
use super::session::{self, SidecarSession};
use super::template::error;
use crate::AppState;
use crate::error::AppResult;
use crate::ledger::sidecar::{SidecarBank, SidecarErrorCode};

/// Attempts in a row that may end without an answer before the password is forgotten.
const MAX_UNANSWERED: u64 = 2;

/// The bank did not answer: the password is kept, for one more attempt.
pub const RECONNECT_UNANSWERED: &str = "RECONNECT_UNANSWERED";
/// The bank did not answer again: the password was forgotten.
pub const PASSWORD_FORGOTTEN: &str = "PASSWORD_FORGOTTEN";

/// A login and its password, wiped from memory when dropped. Copies made to read or send them as
/// JSON are not.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub login: String,
    pub password: String,
}

impl Drop for Credentials {
    fn drop(&mut self) {
        self.login.zeroize();
        self.password.zeroize();
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials[redacted]")
    }
}

impl Credentials {
    pub fn new(login: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            login: login.into(),
            password: password.into(),
        }
    }

    /// What `encrypted_credentials` holds.
    pub fn encrypt(&self, state: &AppState) -> AppResult<String> {
        encrypt(state, &self.login, Some(&self.password), 0)
    }

    /// A damaged value (malformed, blank login or password) is refused, never replayed as empty.
    pub fn parse(plain: &str) -> Option<Self> {
        Stored::parse(plain)?.credentials.take()
    }
}

/// `encrypted_credentials`, read.
struct Stored {
    login: String,
    /// None once the password was forgotten.
    credentials: Option<Credentials>,
    /// Attempts in a row that ended without an answer.
    unanswered: u64,
}

impl Drop for Stored {
    fn drop(&mut self) {
        self.login.zeroize();
    }
}

impl Stored {
    fn parse(plain: &str) -> Option<Self> {
        let node: Value = serde_json::from_str(plain).ok()?;
        let text = |key: &str| {
            let value = match node.get(key)? {
                Value::String(s) => s.clone(),
                Value::Null => return None,
                other => other.to_string(),
            };
            (!value.trim().is_empty()).then_some(value)
        };
        let login = text("login")?;
        Some(Self {
            credentials: text("password")
                .map(|password| Credentials::new(login.as_str(), password)),
            login,
            unanswered: node.get("unanswered").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    /// None without stored credentials, else what they hold or the kind of damage.
    fn read(state: &AppState, session: &SidecarSession) -> Option<Result<Self, &'static str>> {
        let encrypted = session.encrypted_credentials.as_deref()?;
        Some(match state.crypto.decrypt(encrypted).map(Zeroizing::new) {
            Ok(plain) => Self::parse(&plain).ok_or("malformed"),
            Err(_) => Err("CryptoError"),
        })
    }

    /// For a sign-in: unreadable credentials are logged.
    fn of(state: &AppState, session: &SidecarSession) -> Option<Self> {
        // Only the kind: neither the stored value nor what it decrypted to belongs in a log.
        Self::read(state, session)?
            .inspect_err(|kind| {
                tracing::warn!(
                    "Stored {} credentials are unreadable (member={}; type={kind})",
                    session.bank.label(),
                    session.member_id
                );
            })
            .ok()
    }
}

fn to_json(login: &str, password: Option<&str>, unanswered: u64) -> String {
    let mut stored = Map::new();
    stored.insert("login".into(), login.into());
    if let Some(password) = password {
        stored.insert("password".into(), password.into());
    }
    if unanswered > 0 {
        stored.insert("unanswered".into(), unanswered.into());
    }
    Value::Object(stored).to_string()
}

fn encrypt(
    state: &AppState,
    login: &str,
    password: Option<&str>,
    unanswered: u64,
) -> AppResult<String> {
    let plain = Zeroizing::new(to_json(login, password, unanswered));
    Ok(state.crypto.encrypt(&plain)?)
}

/// What a status may say of a session's stored credentials: never their value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Remembered {
    pub login: bool,
    pub password: bool,
    /// The last attempt with this password has had no answer: another one takes the member's click.
    pub unanswered: bool,
}

/// Silent about unreadable credentials: a status is polled, and would log them each time.
pub fn remembered(state: &AppState, session: &SidecarSession) -> Remembered {
    let Some(Ok(stored)) = Stored::read(state, session) else {
        return Remembered::default();
    };
    Remembered {
        login: true,
        password: stored.credentials.is_some(),
        unanswered: stored.credentials.is_some() && stored.unanswered > 0,
    }
}

/// The login the member's last remembered sign-in used, or INVALID_CREDENTIALS without one.
pub async fn login(state: &AppState, bank: SidecarBank, member_id: i64) -> AppResult<String> {
    let session = session::find(&state.db, bank, member_id).await?;
    let stored = session.and_then(|session| Stored::of(state, &session));
    let login = stored.map(|stored| stored.login.clone()).ok_or_else(|| {
        error(
            SidecarErrorCode::InvalidCredentials,
            format!("No {} login is remembered. Please enter it.", bank.label()),
        )
    })?;
    Ok(login)
}

/// The stored credentials, for one attempt the member asked for. The attempt is counted here,
/// before anything is sent, so that one cut short by a restart counts too; `accepted` or `failed`
/// settles it.
pub async fn begin_attempt(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
) -> AppResult<Attempt> {
    let label = bank.label();
    let missing = || {
        error(
            SidecarErrorCode::SessionExpired,
            format!("No stored {label} password. Please sign in."),
        )
    };
    let mut tx = state.db.begin().await?;
    let mut current = session::find_for_update(&mut tx, bank, member_id)
        .await?
        .filter(|s| s.encrypted_credentials.is_some())
        .ok_or_else(missing)?;
    let stored = Stored::of(state, &current);
    let (attempt, left) = match &stored {
        // Unreadable, so of no use to any attempt: cleared.
        None => (Err(missing()), None),
        Some(stored) => match &stored.credentials {
            None => return Err(missing().into()),
            // The last attempt was cut short, and the one before it had no answer.
            Some(_) if stored.unanswered >= MAX_UNANSWERED => (
                Err(forgotten(bank)),
                Some(encrypt(state, &stored.login, None, 0)?),
            ),
            Some(credentials) => {
                let count = stored.unanswered + 1;
                let counted = encrypt(state, &stored.login, Some(&credentials.password), count)?;
                let credentials = credentials.clone();
                (Ok(Attempt { credentials, count }), Some(counted))
            }
        },
    };
    current.encrypted_credentials = left;
    session::save(&mut tx, &current, state.clock.now()).await?;
    tx.commit().await?;
    Ok(attempt?)
}

/// Counts a sign-in the member typed when it sends the stored password again: that is one more
/// attempt with it. Never refused, even past the limit: the member asked for this very one. None
/// when it is another password, or another login.
pub async fn begin_typed(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
    typed: &Credentials,
) -> AppResult<Option<Attempt>> {
    let mut tx = state.db.begin().await?;
    let mut attempt = None;
    if let Some(mut current) = session::find_for_update(&mut tx, bank, member_id).await?
        && let Some(stored) = Stored::of(state, &current)
        && stored.credentials.as_ref() == Some(typed)
    {
        let count = stored.unanswered + 1;
        let counted = encrypt(state, &typed.login, Some(&typed.password), count)?;
        current.encrypted_credentials = Some(counted);
        session::save(&mut tx, &current, state.clock.now()).await?;
        let credentials = typed.clone();
        attempt = Some(Attempt { credentials, count });
    }
    tx.commit().await?;
    Ok(attempt)
}

/// One use of the stored credentials, already counted.
pub struct Attempt {
    pub credentials: Credentials,
    count: u64,
}

/// The bank accepted the password of this attempt: the count starts over.
pub async fn accepted(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
    attempt: &Attempt,
) -> AppResult<()> {
    settle(state, bank, member_id, &attempt.credentials, Some(0)).await
}

/// The bank accepted a typed password: another one stored for that login is out of date, and is
/// forgotten now, in case the sign-in stops before its code.
pub async fn typed_accepted(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
    typed: &Credentials,
) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    if let Some(mut current) = session::find_for_update(&mut tx, bank, member_id).await?
        && let Some(stored) = Stored::of(state, &current)
        && stored.login == typed.login
        && stored.credentials.as_ref().is_some_and(|c| c != typed)
    {
        current.encrypted_credentials = Some(encrypt(state, &typed.login, None, 0)?);
        session::save(&mut tx, &current, state.clock.now()).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Settles a failed attempt and answers the error to show. A refusal forgets the password at once,
/// a silence the second time; a failure that says nothing against the password is not counted.
pub async fn failed(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
    attempt: &Attempt,
    failure: SyncError,
) -> AppResult<SyncError> {
    let (kept, shown) = if is_refusal(&failure) {
        (None, failure)
    } else {
        match failure.password {
            PasswordFate::NotSubmitted => (Some(attempt.count - 1), failure),
            PasswordFate::Accepted => (Some(0), failure),
            PasswordFate::Unknown if attempt.count < MAX_UNANSWERED => {
                (Some(attempt.count), unanswered(bank))
            }
            PasswordFate::Unknown => (None, forgotten(bank)),
        }
    };
    settle(state, bank, member_id, &attempt.credentials, kept).await?;
    Ok(shown)
}

fn is_refusal(failure: &SyncError) -> bool {
    failure.code() == Some(SidecarErrorCode::InvalidCredentials.as_str())
}

/// Keeps the password with this count, or forgets it. Credentials another login stored meanwhile
/// are left alone.
async fn settle(
    state: &AppState,
    bank: SidecarBank,
    member_id: i64,
    used: &Credentials,
    kept: Option<u64>,
) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    if let Some(mut current) = session::find_for_update(&mut tx, bank, member_id).await?
        && let Some(stored) = Stored::of(state, &current)
        && stored.credentials.as_ref() == Some(used)
    {
        let password = kept.map(|_| used.password.as_str());
        let settled = encrypt(state, &used.login, password, kept.unwrap_or(0))?;
        current.encrypted_credentials = Some(settled);
        session::save(&mut tx, &current, state.clock.now()).await?;
    }
    tx.commit().await?;
    Ok(())
}

fn unanswered(bank: SidecarBank) -> SyncError {
    let label = bank.label();
    SyncError::with_code(
        RECONNECT_UNANSWERED,
        format!("{label} did not answer. If your password changed, enter the new one."),
    )
}

fn forgotten(bank: SidecarBank) -> SyncError {
    let label = bank.label();
    SyncError::with_code(
        PASSWORD_FORGOTTEN,
        format!(
            "{label} did not answer twice in a row, so the stored password was forgotten. Please enter it."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_round_trip_unshown_and_damaged_ones_are_refused() {
        let stored = to_json("C123", Some("pa\"ss"), 0);
        assert_eq!(stored, r#"{"login":"C123","password":"pa\"ss"}"#);
        let read = Credentials::parse(&stored).expect("readable");
        assert_eq!(
            (read.login.as_str(), read.password.as_str()),
            ("C123", "pa\"ss")
        );
        assert_eq!(format!("{read:?}"), "Credentials[redacted]");
        for damaged in [
            "not json",
            r#"{"login":"C123","password":" "}"#,
            r#"{"password":"x"}"#,
        ] {
            assert!(Credentials::parse(damaged).is_none(), "{damaged}");
        }
    }

    #[test]
    fn a_login_without_its_password_is_known_but_cannot_sign_in() {
        let kept = to_json("C123", None, 0);
        assert_eq!(kept, r#"{"login":"C123"}"#);
        let stored = Stored::parse(&kept).expect("readable");
        assert_eq!(stored.login, "C123");
        assert!(stored.credentials.is_none() && Credentials::parse(&kept).is_none());
        let counted = Stored::parse(&to_json("C123", Some("secret"), 2)).expect("readable");
        assert_eq!(counted.unanswered, 2);
    }
}
