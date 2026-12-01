use super::policy::{EnterpriseAllowRuleType, EnterprisePolicy};
use crate::{
    config::{deserialize_encrypted, serialize_encrypted},
    utils::{dirs, help},
};
use anyhow::{Context as _, Result, bail};
use clash_verge_logging::{Type, logging};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::sync::Mutex;

const ENTERPRISE_STATE_FILE: &str = "enterprise.yaml";
const PRODUCTION_API_BASE_URL: &str = "https://api.chineuro.cn/gateway/api";
const PRODUCTION_KEYCLOAK_BASE_URL: &str = "https://auth.chineuro.cn";
// Pre-release builds persisted these test endpoints as their defaults.
const LEGACY_TEST_API_BASE_URL: &str = "https://api-t.taxspace.cn/gateway/api";
const LEGACY_TEST_KEYCLOAK_BASE_URL: &str = "https://kc-t.taxspace.cn";

/// Serializes writes to the state file and counts sign-ins, sign-outs and config changes, so a result
/// computed across a network request cannot overwrite a newer session. Never hold it across a request.
static SESSION_GENERATION: Mutex<u64> = Mutex::const_new(0);

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseState {
    #[serde(default)]
    pub config: EnterpriseConfig,
    #[serde(default)]
    pub session: EnterpriseSession,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_policy: Option<EnterpriseCachedPolicy>,
}

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseStateView {
    pub config: EnterpriseConfig,
    pub session: EnterpriseSessionView,
    #[serde(default)]
    pub advanced_access: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_status: Option<EnterprisePolicyStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_resources: Vec<EnterpriseAllowedResource>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseConfig {
    pub enabled: bool,
    pub iam_base_url: String,
    pub policy_base_url: String,
    pub keycloak_base_url: String,
    pub keycloak_realm: String,
    pub keycloak_client_id: String,
    pub keycloak_redirect_uri: String,
    pub app_code: String,
}

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseConfigPatch {
    pub enabled: Option<bool>,
    pub iam_base_url: Option<String>,
    pub policy_base_url: Option<String>,
    pub keycloak_base_url: Option<String>,
    pub keycloak_realm: Option<String>,
    pub keycloak_client_id: Option<String>,
    pub keycloak_redirect_uri: Option<String>,
    pub app_code: Option<String>,
}

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseSession {
    pub authenticated: bool,
    pub is_super_admin: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_token_expires_at: Option<String>,
    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub access_token: Option<String>,
    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_auth: Option<EnterprisePendingAuth>,
}

#[derive(Default, Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseSessionView {
    pub authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_token_expires_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterprisePendingAuth {
    pub state: String,
    pub redirect_uri: String,
    pub created_at: String,
    #[serde(
        serialize_with = "serialize_encrypted",
        deserialize_with = "deserialize_encrypted",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub code_verifier: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseCachedPolicy {
    pub synced_at: String,
    pub policy: EnterprisePolicy,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterprisePolicyStatus {
    pub version: String,
    pub mode: String,
    pub expires_at: String,
    pub synced_at: String,
    pub valid: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnterpriseAllowedResource {
    #[serde(rename = "type")]
    pub rule_type: String,
    pub value: String,
}

impl Default for EnterpriseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            iam_base_url: PRODUCTION_API_BASE_URL.into(),
            policy_base_url: PRODUCTION_API_BASE_URL.into(),
            keycloak_base_url: PRODUCTION_KEYCLOAK_BASE_URL.into(),
            keycloak_realm: "staff".into(),
            keycloak_client_id: "usp-enterprise-proxy".into(),
            keycloak_redirect_uri: "http://127.0.0.1:33221/auth/callback".into(),
            app_code: "company-proxy-desktop".into(),
        }
    }
}

impl EnterpriseConfig {
    pub fn patch(&mut self, patch: EnterpriseConfigPatch) {
        if let Some(enabled) = patch.enabled {
            self.enabled = enabled;
        }
        if let Some(iam_base_url) = non_empty(patch.iam_base_url) {
            self.iam_base_url = iam_base_url;
        }
        if let Some(policy_base_url) = non_empty(patch.policy_base_url) {
            self.policy_base_url = policy_base_url;
        }
        if let Some(keycloak_base_url) = non_empty(patch.keycloak_base_url) {
            self.keycloak_base_url = keycloak_base_url;
        }
        if let Some(keycloak_realm) = non_empty(patch.keycloak_realm) {
            self.keycloak_realm = keycloak_realm;
        }
        if let Some(keycloak_client_id) = non_empty(patch.keycloak_client_id) {
            self.keycloak_client_id = keycloak_client_id;
        }
        if let Some(keycloak_redirect_uri) = non_empty(patch.keycloak_redirect_uri) {
            self.keycloak_redirect_uri = keycloak_redirect_uri;
        }
        if let Some(app_code) = non_empty(patch.app_code) {
            self.app_code = app_code;
        }
    }
}

impl EnterpriseState {
    pub async fn load() -> Self {
        let path = match enterprise_state_path() {
            Ok(path) => path,
            Err(_) => return Self::default(),
        };

        Self::read(&path).await.unwrap_or_else(|err| {
            logging!(warn, Type::Config, "读取企业状态失败，按未登录处理: {err:#}");
            Self::default()
        })
    }

    pub(super) async fn snapshot() -> (u64, Self) {
        let generation = SESSION_GENERATION.lock().await;
        (*generation, Self::load().await)
    }

    /// Writes a result obtained for the session `generation` was taken from, unless that session is gone.
    pub(super) async fn update_if_current(
        generation: u64,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Self> {
        let path = enterprise_state_path()?;
        let mut current = SESSION_GENERATION.lock().await;
        if *current != generation {
            bail!("enterprise session changed while the request was running");
        }
        let (_, state) = Self::commit(&path, &mut current, false, change).await?;
        drop(current);
        Ok(state)
    }

    /// Starts, ends or reconfigures the session. Returns the states before and after.
    pub(crate) async fn replace_session(change: impl FnOnce(&mut Self) -> Result<()>) -> Result<(Self, Self)> {
        let path = enterprise_state_path()?;
        let mut generation = SESSION_GENERATION.lock().await;
        let result = Self::commit(&path, &mut generation, true, change).await;
        drop(generation);
        result
    }

    async fn commit(
        path: &Path,
        generation: &mut u64,
        replaces_session: bool,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<(Self, Self)> {
        let before = match Self::read(path).await {
            Ok(state) => state,
            // A failed read must not turn the result of a request into a signed-out state.
            Err(err) if !replaces_session => return Err(err),
            Err(err) => {
                let backup = path.with_extension("yaml.bak");
                tokio::fs::copy(path, &backup)
                    .await
                    .context("failed to back up the unreadable enterprise state")?;
                logging!(
                    warn,
                    Type::Config,
                    "企业状态无法读取，已备份到 {}: {err:#}",
                    backup.display()
                );
                Self::default()
            }
        };
        let mut state = before.clone();
        change(&mut state)?;
        state.save_to(path).await?;
        if replaces_session || (before.session.authenticated && !state.session.authenticated) {
            *generation += 1;
        }
        Ok((before, state))
    }

    async fn read(path: &Path) -> Result<Self> {
        if !tokio::fs::try_exists(path).await? {
            return Ok(Self::default());
        }
        let mut state = help::read_yaml::<Self>(path).await?;
        state.migrate_legacy_test_endpoints();
        Ok(state)
    }

    /// Tokens and policies issued by the test environment are not valid in production.
    fn migrate_legacy_test_endpoints(&mut self) -> bool {
        let config = &self.config;
        if config.iam_base_url != LEGACY_TEST_API_BASE_URL
            || config.policy_base_url != LEGACY_TEST_API_BASE_URL
            || config.keycloak_base_url != LEGACY_TEST_KEYCLOAK_BASE_URL
        {
            return false;
        }
        self.config.iam_base_url = PRODUCTION_API_BASE_URL.into();
        self.config.policy_base_url = PRODUCTION_API_BASE_URL.into();
        self.config.keycloak_base_url = PRODUCTION_KEYCLOAK_BASE_URL.into();
        self.clear_session();
        self.clear_policy();
        true
    }

    async fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("failed to create enterprise state directory \"{}\"", parent.display()))?;
        }
        help::save_yaml(path, self, Some("# Clash Verge Enterprise State")).await
    }

    pub const fn is_authenticated(&self) -> bool {
        self.config.enabled && self.session.authenticated && self.session.access_token.is_some()
    }

    pub fn clear_session(&mut self) {
        self.session = EnterpriseSession::default();
    }

    pub fn clear_policy(&mut self) {
        self.cached_policy = None;
    }

    pub fn has_valid_cached_policy(&self) -> bool {
        self.cached_policy
            .as_ref()
            .is_some_and(|cached| cached.policy.validate().is_ok())
    }

    /// Ignores expiry: a direct policy grants no network access, so there is nothing to revoke when it lapses.
    pub fn has_direct_policy(&self) -> bool {
        self.is_authenticated()
            && self
                .cached_policy
                .as_ref()
                .is_some_and(|cached| cached.policy.is_direct())
    }

    pub fn needs_proxy(&self) -> bool {
        self.is_authenticated() && self.has_valid_cached_policy() && !self.has_direct_policy()
    }

    pub fn has_advanced_access(&self) -> bool {
        self.is_authenticated()
            && self.has_valid_cached_policy()
            && self
                .cached_policy
                .as_ref()
                .is_some_and(|cached| cached.policy.access.advanced)
    }

    pub fn set_cached_policy(&mut self, policy: EnterprisePolicy) -> Result<()> {
        policy.validate()?;
        self.cached_policy = Some(EnterpriseCachedPolicy {
            synced_at: super::sync::now_rfc3339(),
            policy,
        });
        Ok(())
    }

    pub fn to_view(&self) -> EnterpriseStateView {
        EnterpriseStateView {
            config: self.config.clone(),
            session: EnterpriseSessionView {
                authenticated: self.session.authenticated,
                user_id: self.session.user_id.clone(),
                username: self.session.username.clone(),
                real_name: self.session.real_name.clone(),
                tenant_id: self.session.tenant_id.clone(),
                tenant_code: self.session.tenant_code.clone(),
                access_token_expires_at: self.session.access_token_expires_at.clone(),
            },
            advanced_access: self.has_advanced_access(),
            policy_status: self.cached_policy.as_ref().map(|cached| EnterprisePolicyStatus {
                version: cached.policy.version.clone(),
                mode: cached.policy.mode.clone(),
                expires_at: cached.policy.expires_at.clone(),
                synced_at: cached.synced_at.clone(),
                valid: cached.policy.validate().is_ok(),
            }),
            allowed_resources: self
                .cached_policy
                .as_ref()
                .map(|cached| {
                    cached
                        .policy
                        .allowlist
                        .iter()
                        .map(|rule| EnterpriseAllowedResource {
                            rule_type: match rule.rule_type {
                                EnterpriseAllowRuleType::Domain => "domain",
                                EnterpriseAllowRuleType::DomainSuffix => "domain_suffix",
                                EnterpriseAllowRuleType::IpCidr => "ip_cidr",
                            }
                            .into(),
                            value: rule.value.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// Being signed out of enterprise mode is a normal state, not a configuration error.
#[derive(Debug)]
struct EnterpriseLoginRequired;

impl std::fmt::Display for EnterpriseLoginRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("enterprise mode requires login")
    }
}

impl std::error::Error for EnterpriseLoginRequired {}

/// A direct policy runs without a core; like being signed out, that is not a configuration error.
#[derive(Debug)]
struct EnterpriseProxyNotNeeded;

impl std::fmt::Display for EnterpriseProxyNotNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("enterprise policy does not use a proxy")
    }
}

impl std::error::Error for EnterpriseProxyNotNeeded {}

pub fn ensure_managed_config_allowed(state: &EnterpriseState) -> Result<()> {
    if state.config.enabled && !state.is_authenticated() {
        return Err(EnterpriseLoginRequired.into());
    }
    if state.has_direct_policy() {
        return Err(EnterpriseProxyNotNeeded.into());
    }
    Ok(())
}

pub fn is_proxy_not_needed(err: &anyhow::Error) -> bool {
    err.downcast_ref::<EnterpriseProxyNotNeeded>().is_some()
}

pub fn is_login_required(err: &anyhow::Error) -> bool {
    err.downcast_ref::<EnterpriseLoginRequired>().is_some()
}

pub async fn ensure_personal_mode(operation: &str) -> Result<()> {
    let state = EnterpriseState::load().await;
    if state.config.enabled {
        anyhow::bail!("{operation} is disabled in enterprise managed mode");
    }
    Ok(())
}

pub fn enterprise_state_path() -> Result<PathBuf> {
    Ok(dirs::app_home_dir()?.join(ENTERPRISE_STATE_FILE))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|v| {
        let trimmed = v.trim();
        if trimmed.is_empty() { None } else { Some(trimmed.into()) }
    })
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn commit_tracks_sessions_and_keeps_unreadable_state() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("enterprise-state-{}", nanoid::nanoid!()));
        let path = dir.join(ENTERPRISE_STATE_FILE);
        let mut generation = 0;

        EnterpriseState::commit(&path, &mut generation, true, |state| {
            state.session.authenticated = true;
            Ok(())
        })
        .await?;
        EnterpriseState::commit(&path, &mut generation, false, |state| {
            state.session.username = Some("employee".into());
            Ok(())
        })
        .await?;
        assert_eq!(generation, 1);

        EnterpriseState::commit(&path, &mut generation, false, |state| {
            state.clear_session();
            Ok(())
        })
        .await?;
        assert_eq!(generation, 2);

        tokio::fs::write(&path, "session: [").await?;
        assert!(EnterpriseState::read(&path).await.is_err());
        assert!(
            EnterpriseState::commit(&path, &mut generation, false, |_| Ok(()))
                .await
                .is_err()
        );
        assert_eq!(tokio::fs::read_to_string(&path).await?, "session: [");
        EnterpriseState::commit(&path, &mut generation, true, |_| Ok(())).await?;
        assert_eq!(
            tokio::fs::read_to_string(path.with_extension("yaml.bak")).await?,
            "session: ["
        );
        assert!(EnterpriseState::read(&path).await.is_ok());

        tokio::fs::remove_dir_all(dir).await?;
        Ok(())
    }

    #[test]
    fn default_enterprise_config_points_to_production_environment() {
        let config = EnterpriseConfig::default();

        assert!(config.enabled);
        assert_eq!(config.iam_base_url, "https://api.chineuro.cn/gateway/api");
        assert_eq!(config.policy_base_url, "https://api.chineuro.cn/gateway/api");
        assert_eq!(config.keycloak_base_url, "https://auth.chineuro.cn");
        assert_eq!(config.keycloak_realm, "staff");
        assert_eq!(config.keycloak_client_id, "usp-enterprise-proxy");
        assert_eq!(config.app_code, "company-proxy-desktop");
    }

    #[test]
    fn legacy_test_endpoints_migrate_to_production_and_drop_session() {
        let mut state = EnterpriseState::default();
        state.config.iam_base_url = LEGACY_TEST_API_BASE_URL.into();
        state.config.policy_base_url = LEGACY_TEST_API_BASE_URL.into();
        state.config.keycloak_base_url = LEGACY_TEST_KEYCLOAK_BASE_URL.into();
        state.session.authenticated = true;
        state.session.access_token = Some("test-token".into());

        assert!(state.migrate_legacy_test_endpoints());
        assert_eq!(state.config, EnterpriseConfig::default());
        assert_eq!(state.session, EnterpriseSession::default());

        let mut custom = EnterpriseState::default();
        custom.config.keycloak_base_url = LEGACY_TEST_KEYCLOAK_BASE_URL.into();
        assert!(!custom.migrate_legacy_test_endpoints());
    }

    #[test]
    fn is_authenticated_requires_enabled_state_and_access_token() {
        let mut state = EnterpriseState::default();
        state.config.enabled = true;
        state.session.authenticated = true;

        assert!(!state.is_authenticated());

        state.session.access_token = Some("token".into());

        assert!(state.is_authenticated());
    }

    #[test]
    fn clear_session_removes_tokens() {
        let mut state = EnterpriseState::default();
        state.session.authenticated = true;
        state.session.access_token = Some("access".into());
        state.session.refresh_token = Some("refresh".into());

        state.clear_session();

        assert_eq!(state.session, EnterpriseSession::default());
    }

    #[test]
    fn state_view_does_not_expose_tokens() {
        let mut state = EnterpriseState::default();
        state.session.authenticated = true;
        state.session.username = Some("alice".into());
        state.session.access_token = Some("access".into());
        state.session.refresh_token = Some("refresh".into());

        let view = state.to_view();

        assert!(view.session.authenticated);
        assert_eq!(view.session.username.as_deref(), Some("alice"));
    }

    #[test]
    fn state_view_exposes_allowed_resources_without_proxy_details() {
        let mut state = EnterpriseState::default();
        state.cached_policy = Some(EnterpriseCachedPolicy {
            synced_at: "2026-05-11T00:00:00Z".into(),
            policy: EnterprisePolicy {
                version: "v1".into(),
                mode: "managed-allowlist".into(),
                expires_at: "2099-01-01T00:00:00Z".into(),
                refresh_after_seconds: 600,
                proxy: Some(super::super::policy::EnterpriseProxy {
                    name: "company-proxy".into(),
                    proxy_type: "http".into(),
                    server: "proxy.company.example".into(),
                    port: 443,
                    tls: Some(true),
                    username: None,
                    password: None,
                    extra: std::collections::BTreeMap::new(),
                }),
                allowlist: vec![super::super::policy::EnterpriseAllowRule {
                    rule_type: super::super::policy::EnterpriseAllowRuleType::DomainSuffix,
                    value: ".corp.company.example".into(),
                }],
                access: Default::default(),
            },
        });

        let view = state.to_view();

        assert_eq!(view.allowed_resources.len(), 1);
        assert_eq!(view.allowed_resources[0].rule_type, "domain_suffix");
        assert_eq!(view.allowed_resources[0].value, ".corp.company.example");
    }

    #[test]
    fn config_patch_ignores_empty_strings() {
        let mut config = EnterpriseConfig::default();

        config.patch(EnterpriseConfigPatch {
            keycloak_realm: Some("".into()),
            app_code: Some("company-proxy".into()),
            ..EnterpriseConfigPatch::default()
        });

        assert_eq!(config.keycloak_realm, "staff");
        assert_eq!(config.app_code, "company-proxy");
    }

    #[test]
    fn set_cached_policy_rejects_invalid_policy() {
        let mut state = EnterpriseState::default();
        let policy = EnterprisePolicy {
            version: "".into(),
            mode: "managed-allowlist".into(),
            expires_at: "2099-01-01T00:00:00Z".into(),
            refresh_after_seconds: 600,
            proxy: Some(super::super::policy::EnterpriseProxy {
                name: "company-proxy".into(),
                proxy_type: "http".into(),
                server: "proxy.company.example".into(),
                port: 443,
                tls: Some(true),
                username: None,
                password: None,
                extra: std::collections::BTreeMap::new(),
            }),
            allowlist: vec![super::super::policy::EnterpriseAllowRule {
                rule_type: super::super::policy::EnterpriseAllowRuleType::Domain,
                value: "docs.company.example".into(),
            }],
            access: Default::default(),
        };

        assert!(state.set_cached_policy(policy).is_err());
        assert!(state.cached_policy.is_none());
    }

    #[test]
    fn has_valid_cached_policy_rejects_expired_cached_policy() {
        let mut state = EnterpriseState::default();
        state.cached_policy = Some(EnterpriseCachedPolicy {
            synced_at: "2026-05-11T00:00:00Z".into(),
            policy: EnterprisePolicy {
                version: "v1".into(),
                mode: "managed-allowlist".into(),
                expires_at: "2000-01-01T00:00:00Z".into(),
                refresh_after_seconds: 600,
                proxy: Some(super::super::policy::EnterpriseProxy {
                    name: "company-proxy".into(),
                    proxy_type: "http".into(),
                    server: "proxy.company.example".into(),
                    port: 443,
                    tls: Some(true),
                    username: None,
                    password: None,
                    extra: std::collections::BTreeMap::new(),
                }),
                allowlist: vec![super::super::policy::EnterpriseAllowRule {
                    rule_type: super::super::policy::EnterpriseAllowRuleType::Domain,
                    value: "docs.company.example".into(),
                }],
                access: Default::default(),
            },
        });

        assert!(!state.has_valid_cached_policy());
    }

    #[test]
    fn signed_out_enterprise_mode_needs_login_before_generating_config() {
        let state = EnterpriseState::default();

        let result = ensure_managed_config_allowed(&state);

        assert!(result.as_ref().is_err_and(is_login_required));
    }

    #[test]
    fn signed_in_enterprise_mode_may_generate_config() {
        assert!(ensure_managed_config_allowed(&authenticated_state()).is_ok());
    }

    #[test]
    fn direct_policy_stays_hands_off_even_after_it_expires() {
        for (expires_at, valid) in [("2099-01-01T00:00:00Z", true), ("2000-01-01T00:00:00Z", false)] {
            let mut state = authenticated_state();
            let mut cached = cached_policy(expires_at, false);
            cached.policy.mode = "managed-direct".into();
            state.cached_policy = Some(cached);

            assert!(state.has_direct_policy());
            assert!(!state.needs_proxy());
            assert!(ensure_managed_config_allowed(&state).is_err_and(|err| is_proxy_not_needed(&err)));
            assert_eq!(state.to_view().policy_status.map(|status| status.valid), Some(valid));
        }
    }

    #[test]
    fn personal_mode_may_generate_config() {
        let mut state = EnterpriseState::default();
        state.config.enabled = false;

        assert!(ensure_managed_config_allowed(&state).is_ok());
    }

    fn authenticated_state() -> EnterpriseState {
        let mut state = EnterpriseState::default();
        state.session.authenticated = true;
        state.session.access_token = Some("access".into());
        state
    }

    fn cached_policy(expires_at: &str, advanced: bool) -> EnterpriseCachedPolicy {
        EnterpriseCachedPolicy {
            synced_at: "2026-05-11T00:00:00Z".into(),
            policy: EnterprisePolicy {
                version: "v1".into(),
                mode: "managed-allowlist".into(),
                expires_at: expires_at.into(),
                refresh_after_seconds: 600,
                proxy: Some(super::super::policy::EnterpriseProxy {
                    name: "company-proxy".into(),
                    proxy_type: "http".into(),
                    server: "proxy.company.example".into(),
                    port: 443,
                    tls: Some(true),
                    username: None,
                    password: None,
                    extra: std::collections::BTreeMap::new(),
                }),
                allowlist: vec![super::super::policy::EnterpriseAllowRule {
                    rule_type: super::super::policy::EnterpriseAllowRuleType::Domain,
                    value: "docs.company.example".into(),
                }],
                access: super::super::policy::EnterprisePolicyAccess { advanced },
            },
        }
    }

    #[test]
    fn advanced_access_comes_from_valid_policy() {
        let mut state = authenticated_state();
        state.cached_policy = Some(cached_policy("2099-01-01T00:00:00Z", true));

        assert!(state.to_view().advanced_access);
    }

    #[test]
    fn advanced_access_is_false_when_policy_does_not_grant_it() {
        let mut state = authenticated_state();
        state.cached_policy = Some(cached_policy("2099-01-01T00:00:00Z", false));

        assert!(!state.to_view().advanced_access);
    }

    #[test]
    fn advanced_access_is_false_for_expired_policy() {
        let mut state = authenticated_state();
        state.cached_policy = Some(cached_policy("2000-01-01T00:00:00Z", true));

        assert!(!state.to_view().advanced_access);
    }

    #[test]
    fn advanced_access_is_false_after_logout() {
        let mut state = authenticated_state();
        state.cached_policy = Some(cached_policy("2099-01-01T00:00:00Z", true));
        state.clear_session();

        assert!(!state.to_view().advanced_access);
    }

    #[test]
    fn advanced_access_is_false_after_policy_is_cleared() {
        let mut state = authenticated_state();
        state.cached_policy = Some(cached_policy("2099-01-01T00:00:00Z", true));
        state.clear_policy();

        assert!(!state.to_view().advanced_access);
    }
}
