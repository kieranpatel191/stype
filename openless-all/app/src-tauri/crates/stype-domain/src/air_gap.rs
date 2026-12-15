use serde::{Deserialize, Serialize};

pub fn default_air_gap_patterns() -> Vec<String> {
    vec![
        "com.1password".to_string(),
        "1password".to_string(),
        "com.bitwarden".to_string(),
        "bitwarden".to_string(),
        "com.apple.keychainaccess".to_string(),
        "keepassxc".to_string(),
    ]
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyAirGapConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_air_gap_patterns")]
    pub protected_app_patterns: Vec<String>,
    #[serde(default = "default_true")]
    pub block_cloud_asr: bool,
    #[serde(default = "default_true")]
    pub block_cloud_llm: bool,
}

impl Default for PrivacyAirGapConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            protected_app_patterns: default_air_gap_patterns(),
            block_cloud_asr: true,
            block_cloud_llm: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AirGapEvaluation {
    pub enforced: bool,
    pub matched_pattern: Option<String>,
    pub block_cloud_asr: bool,
    pub block_cloud_llm: bool,
}

pub fn evaluate_privacy_air_gap(
    config: &PrivacyAirGapConfig,
    app_name: Option<&str>,
    bundle_id: Option<&str>,
) -> AirGapEvaluation {
    if !config.enabled {
        return AirGapEvaluation::default();
    }
    let name_lower = app_name.unwrap_or_default().trim().to_ascii_lowercase();
    let bundle_lower = bundle_id.unwrap_or_default().trim().to_ascii_lowercase();
    if name_lower.is_empty() && bundle_lower.is_empty() {
        return AirGapEvaluation::default();
    }

    for raw_pattern in &config.protected_app_patterns {
        let pat = raw_pattern.trim().to_ascii_lowercase();
        if pat.is_empty() {
            continue;
        }
        if (!name_lower.is_empty() && name_lower.contains(&pat))
            || (!bundle_lower.is_empty() && bundle_lower.contains(&pat))
        {
            return AirGapEvaluation {
                enforced: true,
                matched_pattern: Some(raw_pattern.trim().to_string()),
                block_cloud_asr: config.block_cloud_asr,
                block_cloud_llm: config.block_cloud_llm,
            };
        }
    }

    AirGapEvaluation::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_air_gap_protects_password_managers_out_of_the_box() {
        let cfg = PrivacyAirGapConfig::default();
        assert!(cfg.enabled);
        let eval = evaluate_privacy_air_gap(&cfg, Some("1Password"), Some("com.1password.1password"));
        assert!(eval.enforced);
        assert!(eval.block_cloud_asr);
        assert!(eval.block_cloud_llm);
    }

    #[test]
    fn disabled_air_gap_never_enforces() {
        let cfg = PrivacyAirGapConfig {
            enabled: false,
            ..Default::default()
        };
        let eval = evaluate_privacy_air_gap(&cfg, Some("1Password"), Some("com.1password.1password"));
        assert!(!eval.enforced);
    }

    #[test]
    fn enabled_air_gap_matches_bundle_or_app_name_case_insensitively() {
        let cfg = PrivacyAirGapConfig {
            enabled: true,
            ..Default::default()
        };
        let eval = evaluate_privacy_air_gap(&cfg, Some("TextEdit"), Some("com.1Password.mac"));
        assert!(eval.enforced);
        assert_eq!(eval.matched_pattern.as_deref(), Some("com.1password"));
        assert!(eval.block_cloud_asr);
        assert!(eval.block_cloud_llm);
    }

    #[test]
    fn non_matching_app_allows_cloud() {
        let cfg = PrivacyAirGapConfig {
            enabled: true,
            ..Default::default()
        };
        let eval = evaluate_privacy_air_gap(&cfg, Some("Cursor"), Some("com.todesktop.230313mzl4w4u92"));
        assert!(!eval.enforced);
    }
}
