//! The connectors the operator declared, and what each last said of itself. A connector that is
//! down, refuses the key or serves a manifest outside the contract is unusable on its own: the
//! others, and Picsou, go on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use chrono::{DateTime, Utc};
use http::StatusCode;
use serde::Serialize;

use super::manifest::{self, Manifest};
use crate::AppState;
use crate::config::Config;
use crate::connectors::sidecar::base_url;
use crate::connectors::sidecar::client::{API_KEY_HEADER, AUTH_CHALLENGE};
use crate::connectors::snapshot::{CONTRACT_VERSION, REVISION};
use crate::error::{AppError, AppResult, FieldErrors};
use crate::http::json::parse_strict;

/// Says which contract this Picsou speaks, on every call: a connector reads it before answering.
pub const VERSION_HEADER: &str = "X-Picsou-Contract-Version";
pub const REVISION_HEADER: &str = "X-Picsou-Contract-Revision";
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);
/// A manifest is a few fields: anything larger is not one.
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// A manifest read is kept this long; a failure is asked again sooner.
const KEPT: chrono::Duration = chrono::Duration::minutes(10);
const KEPT_AFTER_FAILURE: chrono::Duration = chrono::Duration::seconds(30);

/// One declared connector.
#[derive(Debug, Clone)]
pub struct Declared {
    pub id: String,
    /// Its validated base URL, without a trailing slash.
    pub base: String,
    key: String,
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
}

pub struct Registry {
    declared: Vec<Declared>,
    http: reqwest::Client,
    manifests: Mutex<HashMap<String, Kept>>,
}

impl Registry {
    /// Checks every declared URL as a sidecar's is, so a connector that would receive a login
    /// in cleartext over a network stops startup. `http` must not follow redirects.
    pub fn new(config: &Config, http: reqwest::Client) -> anyhow::Result<Self> {
        let mut declared = Vec::with_capacity(config.external_connectors.len());
        for connector in &config.external_connectors {
            let label = format!("external connector '{}'", connector.id);
            let base = base_url::validate(&label, &connector.url).map_err(anyhow::Error::msg)?;
            if crate::native_sidecars::is_native_url(&base) {
                anyhow::bail!(
                    "APP_EXTERNAL_CONNECTORS: '{}' must be an http(s) URL, not a native target",
                    connector.id
                );
            }
            declared.push(Declared {
                id: connector.id.clone(),
                base,
                key: connector.key.clone(),
            });
        }
        Ok(Self {
            declared,
            http,
            manifests: Mutex::default(),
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

    /// The connector's manifest, read from it unless a recent read is kept.
    pub async fn manifest(&self, connector: &Declared, now: DateTime<Utc>) -> ManifestState {
        if let Some(kept) = self.kept(&connector.id, now) {
            return kept;
        }
        let state = self.read_manifest(connector).await;
        let kept = match state {
            ManifestState::Ready(_) => KEPT,
            _ => KEPT_AFTER_FAILURE,
        };
        self.manifests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                connector.id.clone(),
                Kept {
                    until: now + kept,
                    state: state.clone(),
                },
            );
        state
    }

    fn kept(&self, id: &str, now: DateTime<Utc>) -> Option<ManifestState> {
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
        read(&connector.id, &body)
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
}

/// GET /api/admin/external-connectors: every declared connector and what is wrong with it.
pub async fn admin_list(
    State(state): State<AppState>,
) -> AppResult<axum::Json<Vec<AdminConnector>>> {
    let registry = &state.connectors.external;
    let now = state.clock.now();
    let mut listed = Vec::with_capacity(registry.declared().len());
    for connector in registry.declared() {
        let mut entry = AdminConnector {
            id: connector.id.clone(),
            status: ConnectorStatus::Ready,
            name: None,
            version: None,
            contract_version: None,
            errors: None,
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
    Ok(axum::Json(listed))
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
}
