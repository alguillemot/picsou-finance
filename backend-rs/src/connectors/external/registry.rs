//! The connectors the operator declared, and what each last said of itself. A connector that is
//! down, refuses the key or serves a manifest outside the contract is unusable on its own: the
//! others, and Picsou, go on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
use http::StatusCode;
use serde::Serialize;

use super::connection::{Attempts, SESSION_MAX};
use super::manifest::{self, Logo, Manifest};
use crate::AppState;
use crate::config::{ExternalConnectorConfig, external_connector_key_var};
use crate::connectors::sidecar::client::{API_KEY_HEADER, AUTH_CHALLENGE};
use crate::connectors::sidecar::{Owner, SidecarClient, SidecarHttp, base_url, session};
use crate::connectors::snapshot::{CONTRACT_VERSION, EXPERIMENTAL, REVISION};
use crate::error::{AppError, AppResult, FieldErrors};
use crate::http::json::parse_strict;
use crate::ledger::sidecar::SidecarErrorCode;

/// Says which contract this Picsou speaks, on every call: a connector reads it before answering.
pub const VERSION_HEADER: &str = "X-Picsou-Contract-Version";
pub const REVISION_HEADER: &str = "X-Picsou-Contract-Revision";
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);
/// A manifest is a few fields and at most two logos: anything larger is not one.
const MAX_MANIFEST_BYTES: usize = 160 * 1024;
/// A manifest read is kept this long; a failure is asked again sooner.
const KEPT: chrono::Duration = chrono::Duration::minutes(10);
const KEPT_AFTER_FAILURE: chrono::Duration = chrono::Duration::seconds(30);
/// The column a session keeps its connector's origin in.
const ORIGIN_MAX: usize = 255;

/// One declared connector. What names it lives as long as the process, as the sync queues and
/// the scheduler's sources expect.
#[derive(Clone)]
pub struct Declared {
    pub id: &'static str,
    /// Its validated base URL, without a trailing slash.
    pub base: String,
    key: String,
    key_variable: &'static str,
    /// Scheme, host and port of `base`: what a session is bound to.
    origin: String,
    owner: Owner,
}

impl std::fmt::Debug for Declared {
    /// Without the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}={}", self.id, self.base)
    }
}

impl Declared {
    pub fn owner(&self) -> Owner {
        self.owner
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }
}

fn forever(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// What startup logs once a connector is declared: version 1 of the contract is experimental
/// (docs/features/snapshot-contract.md, "Experimental").
fn experimental(declared: &[Declared]) -> Option<String> {
    let ids: Vec<&str> = declared.iter().map(|connector| connector.id).collect();
    (EXPERIMENTAL && !ids.is_empty()).then(|| {
        format!(
            "External connectors are experimental: what Picsou asks of them may change with any \
             release, so check each one before upgrading (declared: {})",
            ids.join(", ")
        )
    })
}

/// What a connector last said of itself.
#[derive(Debug, Clone)]
pub enum ManifestState {
    Ready(Arc<Manifest>),
    /// No answer, a redirect, or an answer that is not a 200.
    Unreachable,
    /// It refused the key Picsou holds for it: a deployment fault.
    Unauthorized,
    /// It speaks a contract version this Picsou does not.
    Incompatible(u32),
    /// Its manifest breaks the contract: the fields, by their path.
    Invalid(FieldErrors),
}

struct Kept {
    until: DateTime<Utc>,
    state: ManifestState,
    /// The logo of a ready manifest, written again once when the manifest is read.
    logo: Option<Arc<Logo>>,
}

pub struct Registry {
    declared: Vec<Declared>,
    http: reqwest::Client,
    manifests: Mutex<HashMap<String, Kept>>,
    /// The sign-ins waiting for their second factor.
    pub(super) attempts: Attempts,
}

impl Registry {
    /// Checks every declared URL as a sidecar's is, so a connector that would receive a login
    /// in cleartext over a network stops startup. `http` must not follow redirects.
    pub fn new(
        connectors: &[ExternalConnectorConfig],
        http: reqwest::Client,
    ) -> anyhow::Result<Self> {
        let mut declared = Vec::with_capacity(connectors.len());
        for connector in connectors {
            let label = format!("external connector '{}'", connector.id);
            // Refused here and not below, where the message repeats the URL.
            let with_login = reqwest::Url::parse(connector.url.trim()).is_ok_and(|url| {
                !url.username().is_empty() || url.password().is_some() || url.query().is_some()
            });
            if with_login {
                anyhow::bail!(
                    "APP_EXTERNAL_CONNECTORS: the URL of '{}' must hold no login and no query",
                    connector.id
                );
            }
            let base = base_url::validate(&label, &connector.url).map_err(anyhow::Error::msg)?;
            if crate::native_sidecars::is_native_url(&base) {
                anyhow::bail!(
                    "APP_EXTERNAL_CONNECTORS: '{}' must be an http(s) URL, not a native target",
                    connector.id
                );
            }
            let origin = reqwest::Url::parse(&base)
                .map_err(|_| {
                    anyhow::anyhow!("APP_EXTERNAL_CONNECTORS: '{}' has no origin", connector.id)
                })?
                .origin()
                .ascii_serialization();
            if origin.len() > ORIGIN_MAX {
                anyhow::bail!(
                    "APP_EXTERNAL_CONNECTORS: the host of '{}' is too long",
                    connector.id
                );
            }
            let id = forever(connector.id.clone());
            declared.push(Declared {
                id,
                base,
                key: connector.key.clone(),
                key_variable: forever(external_connector_key_var(id)),
                origin,
                owner: Owner::connector(
                    id,
                    forever(format!("external connector {id}")),
                    forever(format!("ext-{id}")),
                )
                .with_session_max(SESSION_MAX),
            });
        }
        if let Some(line) = experimental(&declared) {
            tracing::warn!("{line}");
        }
        Ok(Self {
            declared,
            http,
            manifests: Mutex::default(),
            attempts: Attempts::default(),
        })
    }

    pub fn declared(&self) -> &[Declared] {
        &self.declared
    }

    pub fn find(&self, id: &str) -> Option<&Declared> {
        self.declared.iter().find(|connector| connector.id == id)
    }

    /// A request to the connector, carrying its own key and the contract this Picsou speaks.
    pub fn request(
        &self,
        connector: &Declared,
        method: http::Method,
        path: &str,
    ) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", connector.base))
            .header(API_KEY_HEADER, &connector.key)
            .header(VERSION_HEADER, CONTRACT_VERSION)
            .header(REVISION_HEADER, REVISION)
    }

    /// The client of a connector's sign-in and sync calls, with the contract headers on each.
    /// `attempt_expired` is what a bare 410 means for the call.
    pub fn client(&self, connector: &Declared, attempt_expired: SidecarErrorCode) -> SidecarClient {
        let mut headers = http::HeaderMap::new();
        for (name, value) in [
            (VERSION_HEADER, CONTRACT_VERSION),
            (REVISION_HEADER, REVISION),
        ] {
            let name = http::HeaderName::from_bytes(name.as_bytes()).expect("a header name");
            headers.insert(name, value.into());
        }
        let http = SidecarHttp::external(
            self.http.clone(),
            connector.base.clone(),
            connector.key.clone(),
            connector.key_variable,
            connector.owner.label(),
            headers,
        );
        SidecarClient::external(http, connector.owner.label(), attempt_expired)
    }

    /// The connector's manifest, read from it unless a recent read is kept.
    pub async fn manifest(&self, connector: &Declared, now: DateTime<Utc>) -> ManifestState {
        if let Some(kept) = self.kept(connector.id, now) {
            return kept;
        }
        let state = self.read_manifest(connector).await;
        let (kept, logo) = match &state {
            ManifestState::Ready(manifest) => (KEPT, manifest.stored_logo().map(Arc::new)),
            _ => (KEPT_AFTER_FAILURE, None),
        };
        self.manifests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                connector.id.to_owned(),
                Kept {
                    until: now + kept,
                    state: state.clone(),
                    logo,
                },
            );
        state
    }

    /// The logo of the manifest last read, while that read is still kept.
    pub(super) fn logo(&self, id: &str, now: DateTime<Utc>) -> Option<Arc<Logo>> {
        let manifests = self.manifests.lock().unwrap_or_else(|e| e.into_inner());
        manifests
            .get(id)
            .filter(|kept| now < kept.until)
            .and_then(|kept| kept.logo.clone())
    }

    /// What the connector last said, while that read is still kept: it is not asked.
    pub(super) fn kept(&self, id: &str, now: DateTime<Utc>) -> Option<ManifestState> {
        let manifests = self.manifests.lock().unwrap_or_else(|e| e.into_inner());
        manifests
            .get(id)
            .filter(|kept| now < kept.until)
            .map(|kept| kept.state.clone())
    }

    async fn read_manifest(&self, connector: &Declared) -> ManifestState {
        let sent = self
            .request(connector, http::Method::GET, "/manifest")
            .timeout(MANIFEST_TIMEOUT)
            .send()
            .await;
        let mut response = match sent {
            Ok(response) => response,
            Err(error) => {
                tracing::info!(
                    "external connector {} is unreachable: {}",
                    connector.id,
                    error.without_url()
                );
                return ManifestState::Unreachable;
            }
        };
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED
            && response
                .headers()
                .get_all(http::header::WWW_AUTHENTICATE)
                .iter()
                .any(|v| v.to_str().is_ok_and(|v| v.contains(AUTH_CHALLENGE)))
        {
            tracing::warn!("external connector {} refused its key", connector.id);
            return ManifestState::Unauthorized;
        }
        if status != StatusCode::OK {
            tracing::info!(
                "external connector {} answered {status} for its manifest",
                connector.id
            );
            return ManifestState::Unreachable;
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= MAX_MANIFEST_BYTES => {
                    body.extend_from_slice(&chunk);
                }
                Ok(Some(_)) => {
                    let too_large = format!("must be at most {MAX_MANIFEST_BYTES} bytes");
                    return ManifestState::Invalid(FieldErrors::from([(
                        "body".to_owned(),
                        too_large,
                    )]));
                }
                Ok(None) => break,
                Err(_) => return ManifestState::Unreachable,
            }
        }
        read(connector.id, &body)
    }
}

/// A manifest's bytes, checked.
pub fn read(id: &str, body: &[u8]) -> ManifestState {
    let manifest: Manifest = match parse_strict(body) {
        Ok(manifest) => manifest,
        Err(AppError::Validation(errors)) => return ManifestState::Invalid(errors),
        Err(_) => {
            let not_json = ("body".to_owned(), "is not JSON".to_owned());
            return ManifestState::Invalid(FieldErrors::from([not_json]));
        }
    };
    if manifest.contract_version != CONTRACT_VERSION {
        return ManifestState::Incompatible(manifest.contract_version);
    }
    match manifest::validate(id, &manifest) {
        Ok(()) => ManifestState::Ready(Arc::new(manifest)),
        Err(errors) => ManifestState::Invalid(errors),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConnectorStatus {
    Ready,
    Unreachable,
    Unauthorized,
    Incompatible,
    ManifestInvalid,
    /// No longer declared, while members still hold a connection to it.
    Removed,
}

/// One declared connector, as the administrator sees it.
#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminConnector {
    id: String,
    status: ConnectorStatus,
    name: Option<String>,
    version: Option<String>,
    /// The contract version it speaks, when this Picsou does not.
    contract_version: Option<u32>,
    /// The fields of its manifest that break the contract.
    errors: Option<FieldErrors>,
    /// How many members hold a connection to it.
    connections: i64,
}

/// GET /api/admin/external-connectors: every declared connector and what is wrong with it.
pub async fn admin_list(
    State(state): State<AppState>,
) -> AppResult<axum::Json<Vec<AdminConnector>>> {
    let registry = &state.connectors.external;
    let now = state.clock.now();
    let connected = session::external_connections(&state.db).await?;
    let mut listed = Vec::with_capacity(registry.declared().len());
    for connector in registry.declared() {
        let held = connected.iter().find(|(id, ..)| id == connector.id);
        let mut entry = AdminConnector {
            id: connector.id.to_owned(),
            status: ConnectorStatus::Ready,
            // Until its manifest is read: the name its members' connections were opened with,
            // which was accepted then. A manifest that is refused names nothing.
            name: held.and_then(|(_, name, _)| name.clone()),
            version: None,
            contract_version: None,
            errors: None,
            connections: held.map_or(0, |(.., count)| *count),
        };
        match registry.manifest(connector, now).await {
            ManifestState::Ready(manifest) => {
                entry.name = Some(manifest.name.clone());
                entry.version.clone_from(&manifest.version);
            }
            ManifestState::Unreachable => entry.status = ConnectorStatus::Unreachable,
            ManifestState::Unauthorized => entry.status = ConnectorStatus::Unauthorized,
            ManifestState::Incompatible(version) => {
                entry.status = ConnectorStatus::Incompatible;
                entry.contract_version = Some(version);
            }
            ManifestState::Invalid(errors) => {
                entry.status = ConnectorStatus::ManifestInvalid;
                entry.errors = Some(errors);
            }
        }
        listed.push(entry);
    }
    // A connector taken out of the declaration keeps its members' sessions, which nothing uses:
    // shown under the name they were opened with, until the administrator removes them.
    for (id, name, connections) in connected {
        if registry.find(&id).is_none() {
            listed.push(AdminConnector {
                id,
                status: ConnectorStatus::Removed,
                name,
                version: None,
                contract_version: None,
                errors: None,
                connections,
            });
        }
    }
    Ok(axum::Json(listed))
}

/// DELETE /api/admin/external-connectors/{id}/sessions: forgets the sessions left by a connector
/// that is no longer declared. Those of a declared one are each member's to remove.
pub async fn admin_forget(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    if state.connectors.external.find(&id).is_some() {
        return Err(AppError::status(
            StatusCode::CONFLICT,
            "The connector is still declared",
        ));
    }
    session::delete_external(&state.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference connector's manifest, as its sidecar serves it.
    const EXAMPLE: &str = include_str!("../../../../services/example-auth/manifest.json");

    #[test]
    fn the_reference_connector_serves_a_manifest_inside_the_contract() {
        match read("example", EXAMPLE.as_bytes()) {
            ManifestState::Ready(manifest) => {
                assert_eq!(manifest.name, "Example Club");
                assert!(manifest.can_logout() && manifest.syncs_unattended());
            }
            other => panic!("{other:?}"),
        }
    }

    const CLUB_KEY: &str = "my-club-key-0123456789abcdef0123456789";

    fn registry(url: &str) -> Result<Registry, String> {
        let club = ExternalConnectorConfig {
            id: "my-club".to_owned(),
            url: url.to_owned(),
            key: CLUB_KEY.to_owned(),
        };
        Registry::new(&[club], reqwest::Client::new()).map_err(|error| error.to_string())
    }

    #[test]
    fn startup_says_a_declared_connector_is_experimental_and_never_its_key() {
        let registry = registry("http://my-club:8001/").expect("a declaration");
        let line = experimental(registry.declared()).expect("a line");
        assert!(
            line.contains("experimental") && line.contains("my-club"),
            "{line}"
        );
        assert_eq!(experimental(&[]), None);
        assert_eq!(
            format!("{:?}", registry.declared()),
            "[my-club=http://my-club:8001]"
        );
    }

    #[test]
    fn a_url_that_holds_a_login_is_refused_without_being_repeated() {
        for url in [
            "https://ada:hunter2@connector.example",
            "https://hunter2@connector.example",
            "https://connector.example/?token=hunter2",
        ] {
            let refusal = registry(url).err().expect("refused");
            assert!(refusal.contains("'my-club'"), "{refusal}");
            assert!(!refusal.contains("hunter2"), "{refusal}");
        }
    }
}
