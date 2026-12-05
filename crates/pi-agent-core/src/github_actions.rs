use crate::proxy::ProxyConfig;
use anyhow::{bail, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowSchedule {
    IntervalMinutes(u32),
    DailyUtc { hour: u8, minute: u8 },
    WeeklyUtc { weekday: u8, hour: u8, minute: u8 },
    Cron(String),
}

impl WorkflowSchedule {
    pub fn to_cron(&self) -> String {
        match self {
            Self::IntervalMinutes(mins) => {
                let m = (*mins).max(5);
                if m < 60 {
                    format!("*/{m} * * * *")
                } else {
                    let hrs = (m / 60).clamp(1, 23);
                    format!("0 */{hrs} * * *")
                }
            }
            Self::DailyUtc { hour, minute } => format!("{} {} * * *", (*minute).min(59), (*hour).min(23)),
            Self::WeeklyUtc { weekday, hour, minute } => {
                format!("{} {} * * {}", (*minute).min(59), (*hour).min(23), (*weekday).min(6))
            }
            Self::Cron(expr) => {
                let t = expr.trim();
                if t.split_whitespace().count() == 5 {
                    t.to_string()
                } else {
                    "0 9 * * *".to_string()
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorkflowExportSpec {
    pub name: String,
    pub slug: String,
    pub prompt: String,
    pub schedule: WorkflowSchedule,
    pub base_branch: String,
    pub model: String,
    pub create_pr: bool,
}

fn sanitize_slug(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "task".into()
    } else {
        clean.chars().take(40).collect()
    }
}

fn yaml_double_quoted(raw: &str) -> String {
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!("\"{escaped}\"")
}

pub fn generate_github_actions_yaml(spec: &WorkflowExportSpec) -> String {
    let cron_expr = spec.schedule.to_cron();
    let slug = sanitize_slug(&spec.slug);
    let branch_prefix = format!("codex-auto/{slug}");
    let base_branch = if spec.base_branch.trim().is_empty() {
        "main"
    } else {
        spec.base_branch.trim()
    };
    let model = if spec.model.trim().is_empty() {
        "gpt-4o"
    } else {
        spec.model.trim()
    };

    let pr_step = if spec.create_pr {
        format!(
            r#"
      - name: Create Pull Request if changes detected
        if: ${{{{ steps.diff.outputs.changed == 'true' }}}}
        env:
          GH_TOKEN: ${{{{ secrets.GITHUB_TOKEN }}}}
        run: |
          BRANCH="{branch_prefix}-${{{{ github.run_id }}}}"
          git config user.name "codex-native-bot"
          git config user.email "codex-native-bot@users.noreply.github.com"
          git checkout -b "$BRANCH"
          git add -A
          git commit -m {commit_msg}
          git push origin "$BRANCH"
          gh pr create --base {base_branch} --head "$BRANCH" --title {pr_title} --body "Automated run triggered by GitHub Actions ({slug})."
"#,
            commit_msg = yaml_double_quoted(&format!("chore(auto): {}", spec.name)),
            pr_title = yaml_double_quoted(&format!("[Auto] {}", spec.name)),
        )
    } else {
        String::new()
    };

    format!(
        r#"name: {wf_name}

on:
  schedule:
    - cron: "{cron_expr}"
  workflow_dispatch:
    inputs:
      prompt_override:
        description: "Optional prompt override for manual dispatch"
        required: false
        default: ""

permissions:
  contents: write
  pull-requests: write

jobs:
  codex-automation:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - name: Run Coding Agent Task (OpenAI-compatible endpoint)
        env:
          CODEX_API_KEY: ${{{{ secrets.CODEX_API_KEY }}}}
          CODEX_API_BASE: ${{{{ secrets.CODEX_API_BASE }}}}
          CODEX_MODEL: {model_q}
          DEFAULT_PROMPT: {prompt_q}
          PROMPT_OVERRIDE: ${{{{ inputs.prompt_override }}}}
        run: |
          if [ -z "$CODEX_API_KEY" ]; then
            echo "Missing CODEX_API_KEY repository secret. Set it via Settings -> Secrets or 'Sync API Key' button."
            exit 1
          fi
          PROMPT="${{PROMPT_OVERRIDE:-$DEFAULT_PROMPT}}"
          API_BASE="${{CODEX_API_BASE:-https://api.openai.com/v1}}"
          echo "Running offline scheduled prompt against $API_BASE ($CODEX_MODEL)..."
          # Customize this command to invoke your CLI agent or verification script:
          # codex exec --model "$CODEX_MODEL" "$PROMPT"
          python3 - << 'PY'
          import json, os, urllib.request
          url = os.environ["API_BASE"].rstrip("/") + "/chat/completions"
          payload = json.dumps({{
              "model": os.environ["CODEX_MODEL"],
              "messages": [
                  {{"role": "system", "content": "You are running in GitHub Actions automation mode for this repository."}},
                  {{"role": "user", "content": os.environ["PROMPT"]}},
              ],
          }}).encode("utf-8")
          req = urllib.request.Request(
              url,
              data=payload,
              headers={{
                  "Content-Type": "application/json",
                  "Authorization": "Bearer " + os.environ["CODEX_API_KEY"],
              }},
          )
          with urllib.request.urlopen(req, timeout=120) as resp:
              data = json.loads(resp.read().decode("utf-8"))
          content = data["choices"][0]["message"]["content"]
          with open(".codex-auto-report.md", "w", encoding="utf-8") as f:
              f.write(content + "\n")
          print(content[:2000])
          PY

      - name: Check repository diff
        id: diff
        run: |
          if [ -n "$(git status --porcelain)" ]; then
            echo "changed=true" >> "$GITHUB_OUTPUT"
          else
            echo "changed=false" >> "$GITHUB_OUTPUT"
          fi
{pr_step}"#,
        wf_name = yaml_double_quoted(&format!("Codex Auto: {}", spec.name)),
        model_q = yaml_double_quoted(model),
        prompt_q = yaml_double_quoted(&spec.prompt),
    )
}

pub fn write_workflow_file(workspace: &Path, spec: &WorkflowExportSpec) -> Result<PathBuf> {
    let workflows_dir = workspace.join(".github").join("workflows");
    std::fs::create_dir_all(&workflows_dir)?;
    let slug = sanitize_slug(&spec.slug);
    let file_path = workflows_dir.join(format!("codex-auto-{slug}.yml"));
    let yaml = generate_github_actions_yaml(spec);
    std::fs::write(&file_path, yaml)?;
    Ok(file_path)
}

pub fn set_github_repo_secret(
    workspace: &Path,
    proxy: &ProxyConfig,
    secret_name: &str,
    secret_value: &str,
) -> Result<()> {
    anyhow::ensure!(!secret_name.trim().is_empty(), "Secret name must not be empty");
    anyhow::ensure!(!secret_value.trim().is_empty(), "Secret value must not be empty");
    let mut cmd = Command::new("gh");
    cmd.args(["secret", "set", secret_name.trim()])
        .current_dir(workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    proxy.apply_to_command(&mut cmd);

    let mut child = cmd
        .spawn()
        .context("Failed to launch `gh secret set` (ensure GitHub CLI is installed and logged in)")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(secret_value.trim().as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("gh secret set {} failed: {}", secret_name, stderr);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_github_actions_workflow_without_inline_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = WorkflowExportSpec {
            name: "Nightly Lint & Fix".into(),
            slug: "nightly-lint".into(),
            prompt: "Run cargo clippy and fix warnings".into(),
            schedule: WorkflowSchedule::DailyUtc { hour: 2, minute: 30 },
            base_branch: "main".into(),
            model: "gpt-4o".into(),
            create_pr: true,
        };
        let path = write_workflow_file(tmp.path(), &spec).unwrap();
        assert!(path.ends_with(".github/workflows/codex-auto-nightly-lint.yml"));
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("cron: \"30 2 * * *\""));
        assert!(content.contains("workflow_dispatch:"));
        assert!(content.contains("${{ secrets.CODEX_API_KEY }}"));
        assert!(content.contains("gh pr create --base main"));
    }
}
