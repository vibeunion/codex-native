use std::env;

pub const DEFAULT_BRAND_NAME: &str = "Codex Native";
pub const DEFAULT_AGENT_NAME: &str = "Codex Native Agent";
pub const DEFAULT_DESCRIPTION: &str = "Native AI coding desktop";
pub const DEFAULT_SLUG: &str = "codex-native";
pub const DEFAULT_BUNDLE_ID: &str = "com.native.desktop";
pub const DEFAULT_PUBLISHER: &str = "Codex Native Team";
pub const DEFAULT_URL_SCHEME: &str = "agentconfig";
pub const DEFAULT_GITHUB_REPO: &str = "vibeunion/codex-native";
pub const DEFAULT_MARKETPLACE_REPO: &str = "vibeunion/codex-native-marketplace";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    pub brand_name: String,
    pub agent_name: String,
    pub description: String,
}

impl Default for AppIdentity {
    fn default() -> Self {
        Self::from_environment()
    }
}

impl AppIdentity {
    pub fn from_environment() -> Self {
        let brand_name =
            configured_or_baked("APP_BRAND_NAME", option_env!("CNX_BAKED_APP_BRAND_NAME"))
                .unwrap_or_else(|| DEFAULT_BRAND_NAME.into());
        let agent_name = configured("APP_AGENT_NAME")
            .or_else(|| {
                let baked_brand = non_empty_static(option_env!("CNX_BAKED_APP_BRAND_NAME"))
                    .unwrap_or(DEFAULT_BRAND_NAME);
                if brand_name == baked_brand {
                    non_empty_static(option_env!("CNX_BAKED_APP_AGENT_NAME")).map(str::to_owned)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| format!("{brand_name} Agent"));
        let description =
            configured_or_baked("APP_DESCRIPTION", option_env!("CNX_BAKED_APP_DESCRIPTION"))
                .unwrap_or_else(|| DEFAULT_DESCRIPTION.into());
        Self {
            brand_name,
            agent_name,
            description,
        }
    }

    pub fn slug(&self) -> String {
        if let Some(explicit) = configured("APP_SLUG") {
            return slugify(&explicit);
        }
        let baked_brand =
            non_empty_static(option_env!("CNX_BAKED_APP_BRAND_NAME")).unwrap_or(DEFAULT_BRAND_NAME);
        if self.brand_name == baked_brand {
            if let Some(baked_slug) = non_empty_static(option_env!("CNX_BAKED_APP_SLUG")) {
                return slugify(baked_slug);
            }
        }
        slugify(&self.brand_name)
    }

    pub fn compiled_slug() -> String {
        Self::from_environment().slug()
    }

    pub fn executable_name() -> String {
        configured_or_baked("APP_EXE_NAME", option_env!("CNX_BAKED_APP_EXE_NAME"))
            .map(|name| slugify(&name))
            .unwrap_or_else(|| Self::from_environment().slug())
    }

    pub fn bundle_id() -> String {
        configured_or_baked("APP_BUNDLE_ID", option_env!("CNX_BAKED_APP_BUNDLE_ID"))
            .unwrap_or_else(|| DEFAULT_BUNDLE_ID.into())
    }

    pub fn publisher() -> String {
        configured_or_baked("APP_PUBLISHER", option_env!("CNX_BAKED_APP_PUBLISHER"))
            .unwrap_or_else(|| DEFAULT_PUBLISHER.into())
    }

    pub fn url_scheme() -> String {
        configured_or_baked("APP_URL_SCHEME", option_env!("CNX_BAKED_APP_URL_SCHEME"))
            .unwrap_or_else(|| DEFAULT_URL_SCHEME.into())
    }

    pub fn github_repo() -> String {
        configured_or_baked("APP_GITHUB_REPO", option_env!("CNX_BAKED_APP_GITHUB_REPO"))
            .unwrap_or_else(|| DEFAULT_GITHUB_REPO.into())
    }

    pub fn marketplace_repo() -> String {
        configured_or_baked(
            "APP_MARKETPLACE_REPO",
            option_env!("CNX_BAKED_APP_MARKETPLACE_REPO"),
        )
        .unwrap_or_else(|| DEFAULT_MARKETPLACE_REPO.into())
    }

    pub fn default_control_plane_url() -> Option<String> {
        configured_or_baked(
            "APP_CONTROL_PLANE_URL",
            option_env!("CNX_BAKED_APP_CONTROL_PLANE_URL"),
        )
    }

    pub fn default_policy_public_keys() -> Option<String> {
        configured_or_baked(
            "APP_POLICY_PUBLIC_KEYS",
            option_env!("CNX_BAKED_APP_POLICY_PUBLIC_KEYS"),
        )
    }

    pub fn default_provider_name() -> Option<String> {
        configured_or_baked(
            "APP_DEFAULT_PROVIDER_NAME",
            option_env!("CNX_BAKED_APP_DEFAULT_PROVIDER_NAME"),
        )
    }

    pub fn default_provider_base_url() -> Option<String> {
        configured_or_baked(
            "APP_DEFAULT_PROVIDER_BASE_URL",
            option_env!("CNX_BAKED_APP_DEFAULT_PROVIDER_BASE_URL"),
        )
    }

    pub fn default_provider_wire_api() -> String {
        configured_or_baked(
            "APP_DEFAULT_PROVIDER_WIRE_API",
            option_env!("CNX_BAKED_APP_DEFAULT_PROVIDER_WIRE_API"),
        )
        .unwrap_or_else(|| "chat_completions".into())
    }

    pub fn default_provider_model() -> Option<String> {
        configured_or_baked(
            "APP_DEFAULT_PROVIDER_MODEL",
            option_env!("CNX_BAKED_APP_DEFAULT_PROVIDER_MODEL"),
        )
    }

    pub fn default_provider_api_key() -> Option<String> {
        configured_or_baked(
            "APP_PROVIDER_API_KEY",
            option_env!("CNX_BAKED_APP_PROVIDER_API_KEY"),
        )
    }

    pub fn template(&self, value: &str) -> String {
        value
            .replace("{brand}", &self.brand_name)
            .replace("{agent}", &self.agent_name)
            .replace("{description}", &self.description)
    }
}

fn non_empty_static(value: Option<&'static str>) -> Option<&'static str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn configured(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn configured_or_baked(name: &str, baked: Option<&'static str>) -> Option<String> {
    configured(name).or_else(|| non_empty_static(baked).map(str::to_owned))
}

pub fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in value.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        DEFAULT_SLUG.to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{slugify, AppIdentity, DEFAULT_BRAND_NAME};

    #[test]
    fn defaults_are_stable() {
        let identity = AppIdentity {
            brand_name: DEFAULT_BRAND_NAME.into(),
            agent_name: "Codex Native Agent".into(),
            description: "Native AI coding desktop".into(),
        };
        assert_eq!(
            identity.template("{brand} / {agent} / {description}"),
            "Codex Native / Codex Native Agent / Native AI coding desktop"
        );
        assert_eq!(identity.slug(), "codex-native");
    }

    #[test]
    fn empty_values_are_not_used_by_templates() {
        let identity = AppIdentity {
            brand_name: "Example".into(),
            agent_name: "Example Agent".into(),
            description: "Desktop app".into(),
        };
        assert_eq!(identity.template(" {brand} "), " Example ");
        assert_eq!(slugify("  Acme Studio!! "), "acme-studio");
    }

    #[test]
    fn compile_time_baked_values_resolve_without_runtime_env() {
        let identity = AppIdentity::from_environment();
        assert!(!identity.brand_name.is_empty());
        assert!(!identity.slug().is_empty());
        assert!(!AppIdentity::bundle_id().is_empty());
        assert!(!AppIdentity::github_repo().is_empty());
        assert!(!AppIdentity::marketplace_repo().is_empty());
        assert!(!AppIdentity::url_scheme().is_empty());
        assert!(!AppIdentity::executable_name().is_empty());
        if let Some(baked_brand) = option_env!("CNX_BAKED_APP_BRAND_NAME") {
            if std::env::var("APP_BRAND_NAME").is_err() && !baked_brand.trim().is_empty() {
                assert_eq!(identity.brand_name, baked_brand.trim());
            }
        }
    }
}
