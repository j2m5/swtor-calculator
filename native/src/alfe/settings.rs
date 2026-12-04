use super::{cloud_model, local_model_help, provider};

pub(super) const GATEWAY_BASE: &str = "https://78.17.221.62:18443/v1";

#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub base_url: String,
    pub model: Option<String>,
    pub timeout_ms: u64,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            base_url: GATEWAY_BASE.into(),
            model: None,
            timeout_ms: 120_000,
        }
    }
}

fn setting(name: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get(name)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

impl ProviderConfig {
    pub fn from_env() -> Result<Self, String> {
        Self::from_sources(|name| std::env::var(name).ok())
    }

    fn from_sources(env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let base = setting("ALFE_BASE_URL", &env);
        let model = setting("ALFE_MODEL", &env);
        let base = base.or_else(|| model.as_ref().map(|_| "http://127.0.0.1:11434/v1".into()));
        let timeout = setting("ALFE_TIMEOUT_MS", &env)
            .and_then(|v| v.parse().ok())
            .unwrap_or(120_000);
        Self::from_settings(base, model, timeout)
    }

    pub(super) fn from_settings(
        base: Option<String>,
        model: Option<String>,
        timeout_ms: u64,
    ) -> Result<Self, String> {
        let base_url = base
            .as_deref()
            .unwrap_or(GATEWAY_BASE)
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let model = if base_url == GATEWAY_BASE {
            None
        } else {
            provider::validate_base(&base_url)
                .map_err(|_| "AI service invalid development endpoint")?;
            if model.as_deref().is_some_and(cloud_model) {
                return Err(local_model_help());
            }
            model
        };
        Ok(Self {
            base_url,
            model,
            timeout_ms: timeout_ms.clamp(100, 600_000),
        })
    }

    pub(super) fn is_hosted(&self) -> bool {
        self.base_url == GATEWAY_BASE
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_install_defaults_to_fixed_gateway_without_configuration() {
        let config = ProviderConfig::from_sources(|_| None).unwrap();
        assert_eq!(config.base_url, "https://78.17.221.62:18443/v1");
        assert!(config.is_hosted());
        assert!(config.model.is_none());
        assert_eq!(config.timeout_ms, 120_000);
    }

    #[test]
    fn provider_configuration_is_never_read() {
        let config = ProviderConfig::from_sources(|name| {
            assert!(
                name.starts_with("ALFE_"),
                "unexpected provider setting read: {name}"
            );
            None
        })
        .unwrap();
        assert_eq!(config.base_url, "https://78.17.221.62:18443/v1");
        assert!(config.model.is_none());
    }
    #[test]
    fn only_explicit_loopback_development_uses_a_client_model() {
        let config = ProviderConfig::from_sources(|name| match name {
            "ALFE_BASE_URL" => Some("http://127.0.0.1:8080/v1".into()),
            "ALFE_MODEL" => Some("fixture".into()),
            _ => None,
        })
        .unwrap();
        assert!(!config.is_hosted());
        assert_eq!(config.model.as_deref(), Some("fixture"));
        for origin in [
            "https://models.example/v1",
            "http://models.example/v1",
            "https://78.17.221.62:18443/other",
            "https://78.17.221.62:18443/v1?secret=yes",
        ] {
            assert!(ProviderConfig::from_settings(Some(origin.into()), None, 1000).is_err());
        }
        let gateway = ProviderConfig::from_settings(
            Some("https://78.17.221.62:18443/v1/".into()),
            Some("ignored-provider-model".into()),
            1000,
        )
        .unwrap();
        assert!(gateway.model.is_none());
    }
}
