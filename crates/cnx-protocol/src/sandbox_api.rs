use serde::{Deserialize, Serialize};

fn default_branch() -> String {
    "main".into()
}

fn default_memory_mb() -> u32 {
    2048
}

fn default_cpu_limit() -> String {
    "2".into()
}

fn default_status() -> String {
    "running".into()
}

fn default_runtime() -> String {
    "local".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSandboxInfo {
    pub id: String,
    pub repo_url: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    pub image: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default = "default_runtime")]
    pub runtime: String,
    pub created_at: u64,
}

impl Default for RemoteSandboxInfo {
    fn default() -> Self {
        Self {
            id: String::new(),
            repo_url: String::new(),
            branch: default_branch(),
            image: String::new(),
            status: default_status(),
            runtime: default_runtime(),
            created_at: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateRemoteSandboxRequest {
    #[serde(default)]
    pub repo_url: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub allow_network: bool,
    #[serde(default = "default_memory_mb")]
    pub memory_limit_mb: u32,
    #[serde(default = "default_cpu_limit")]
    pub cpu_limit: String,
}

impl Default for CreateRemoteSandboxRequest {
    fn default() -> Self {
        Self {
            repo_url: String::new(),
            branch: default_branch(),
            image: String::new(),
            allow_network: false,
            memory_limit_mb: default_memory_mb(),
            cpu_limit: default_cpu_limit(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSandboxDiffSnapshot {
    pub diff: String,
    pub files: Vec<String>,
    pub branch: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_request_applies_defaults_for_omitted_fields() {
        let req: CreateRemoteSandboxRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(req.branch, "main");
        assert_eq!(req.memory_limit_mb, 2048);
        assert_eq!(req.cpu_limit, "2");
        assert!(!req.allow_network);
    }

    #[test]
    fn sandbox_info_round_trips_via_json() {
        let info = RemoteSandboxInfo {
            id: "sbx-1".into(),
            repo_url: "https://example.com/repo.git".into(),
            branch: "feature".into(),
            image: "ubuntu:24.04".into(),
            status: "running".into(),
            runtime: "docker".into(),
            created_at: 123456,
        };
        let raw = serde_json::to_string(&info).unwrap();
        let decoded: RemoteSandboxInfo = serde_json::from_str(&raw).unwrap();
        assert_eq!(decoded, info);
    }
}
