use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
pub fn valid_profile_component(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 64
        && name.trim() == name
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
        && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionConfig {
    pub id: String,
    pub name: String,
    pub profile: String,
    pub last_url: String,
    pub enabled: bool,
}

impl SessionConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 64
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid browser session identifier"
        );
        ensure!(
            !self.name.is_empty()
                && self.name.len() <= 100
                && !self.name.chars().any(char::is_control),
            "Invalid browser session name"
        );
        ensure!(
            valid_profile_component(&self.profile),
            "Invalid browser profile directory"
        );
        crate::browser::browser_url(&self.last_url)?;
        Ok(())
    }
    pub fn profile_path(&self, data: &Path) -> Result<PathBuf> {
        self.validate()?;
        Ok(data.join("profiles").join(&self.profile))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionLimits {
    pub configured: usize,
    pub resident: usize,
    pub concurrency: usize,
    pub memory_mib: u64,
}
impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            configured: 1,
            resident: 4,
            concurrency: 4,
            memory_mib: 8192,
        }
    }
}
impl SessionLimits {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=100).contains(&self.configured)
                && (1..=100).contains(&self.resident)
                && (1..=100).contains(&self.concurrency),
            "Browser session and concurrency counts must be between 1 and 100"
        );
        ensure!(
            (256..=1_048_576).contains(&self.memory_mib),
            "Invalid browser memory budget"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_profile_components_do_not_alias_reserved_names() {
        assert!(valid_profile_component("Testing profile 2"));
        for name in ["CON", "nul", "LPT1", "COM9", "trailing ", "..", "../Chrome"] {
            assert!(!valid_profile_component(name));
        }
    }
    #[test]
    fn one_hundred_sessions_have_distinct_contained_profiles() {
        let data = Path::new(r"C:\RustBrAuto-test");
        let profiles: std::collections::BTreeSet<_> = (1..=100)
            .map(|i| {
                SessionConfig {
                    id: format!("session-{i}"),
                    name: format!("Browser {i}"),
                    profile: format!("session-{i}"),
                    last_url: "https://example.com".into(),
                    enabled: true,
                }
                .profile_path(data)
                .unwrap()
            })
            .collect();
        assert_eq!(profiles.len(), 100);
        assert!(
            profiles
                .iter()
                .all(|p| p.starts_with(data.join("profiles")))
        );
        let evil = SessionConfig {
            id: "evil".into(),
            name: "Evil".into(),
            profile: "../OtherBrowser".into(),
            last_url: "https://example.com".into(),
            enabled: true,
        };
        assert!(evil.profile_path(data).is_err());
    }
    #[test]
    fn session_limits_are_explicit_and_bounded() {
        assert!(
            SessionLimits {
                configured: 100,
                resident: 100,
                concurrency: 100,
                ..SessionLimits::default()
            }
            .validate()
            .is_ok()
        );
        assert!(
            SessionLimits {
                configured: 101,
                ..SessionLimits::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            SessionLimits {
                concurrency: 0,
                ..SessionLimits::default()
            }
            .validate()
            .is_err()
        );
    }
}
