use anyhow::{bail, Context, Result};
use cnx_providers::proxy::ProxyConfig;
use std::path::{Path, PathBuf};
use std::process::Command;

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
            Self::DailyUtc { hour, minute } => {
                format!("{} {} * * *", (*minute).min(59), (*hour).min(23))
            }
            Self::WeeklyUtc {
                weekday,
                hour,
                minute,
            } => {
                format!(
                    "{} {} * * {}",
                    (*minute).min(59),
                    (*hour).min(23),
                    (*weekday).min(6)
                )
            }
            Self::Cron(expr) => sanitize_cron_expr(expr),
        }
    }
}

fn sanitize_cron_expr(expr: &str) -> String {
    let t = expr.trim();
    if t.split_whitespace().count() == 5
        && t.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '*' | '/' | ',' | '-' | ' '))
    {
        t.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        "0 9 * * *".to_string()
    }
}

fn sanitize_branch_name(raw: &str) -> &str {
    let t = raw.trim();
    if !t.is_empty()
        && !t.starts_with('-')
        && !t.contains("..")
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
    {
        t
    } else {
        "main"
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
        .replace('\r', "\\r")
        .replace('\n', "\\n");
    format!("\"{escaped}\"")
}

pub fn generate_github_actions_yaml(spec: &WorkflowExportSpec) -> String {
    let cron_expr = spec.schedule.to_cron();
    let slug = sanitize_slug(&spec.slug);
    let branch_prefix = format!("codex-auto/{slug}");
    let base_branch = sanitize_branch_name(&spec.base_branch);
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
          COMMIT_MSG: {commit_msg}
          PR_TITLE: {pr_title}
          BASE_BRANCH: {base_branch_q}
        run: |
          BRANCH="{branch_prefix}-${{{{ github.run_id }}}}"
          git config user.name "codex-native-bot"
          git config user.email "codex-native-bot@users.noreply.github.com"
          git checkout -b "$BRANCH"
          git add -A
          git commit -m "$COMMIT_MSG"
          git push origin "$BRANCH"
          gh pr create --base "$BASE_BRANCH" --head "$BRANCH" --title "$PR_TITLE" --body "Automated run triggered by GitHub Actions ({slug})."
"#,
            commit_msg = yaml_double_quoted(&format!("chore(auto): {}", spec.name)),
            pr_title = yaml_double_quoted(&format!("[Auto] {}", spec.name)),
            base_branch_q = yaml_double_quoted(base_branch),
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
          export PROMPT="${{PROMPT_OVERRIDE:-$DEFAULT_PROMPT}}"
          export API_BASE="${{CODEX_API_BASE:-https://api.openai.com/v1}}"
          echo "Running offline scheduled prompt against $API_BASE ($CODEX_MODEL)..."
          # Customize this command to invoke your CLI agent or verification script:
          # codex exec --model "$CODEX_MODEL" "$PROMPT"
          URL="$API_BASE"
          case "$URL" in
            */chat/completions) ;;
            *) URL="${{URL%/}}/chat/completions" ;;
          esac
          PAYLOAD="$(jq -n \
            --arg model "$CODEX_MODEL" \
            --arg prompt "$PROMPT" \
            '{{model: $model, messages: [{{role: "system", content: "You are running in GitHub Actions automation mode for this repository."}}, {{role: "user", content: $prompt}}]}}')"
          curl --fail --silent --show-error --max-time 120 \
            -X POST "$URL" \
            -H "Content-Type: application/json" \
            -H "Authorization: Bearer $CODEX_API_KEY" \
            -d "$PAYLOAD" \
            -o .codex-auto-response.json
          jq -r '.choices[0].message.content // error("Missing choices[0].message.content")' .codex-auto-response.json > .codex-auto-report.md
          printf '\n' >> .codex-auto-report.md
          rm -f .codex-auto-response.json
          head -c 2000 .codex-auto-report.md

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
    let clean_name = secret_name.trim();
    anyhow::ensure!(
        !clean_name.is_empty()
            && clean_name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && clean_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "Invalid GitHub secret name: '{secret_name}'"
    );
    let clean_val = secret_value.trim();
    anyhow::ensure!(!clean_val.is_empty(), "Secret value must not be empty");
    let mut cmd = Command::new("gh");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(["secret", "set", clean_name])
        .current_dir(workspace);
    proxy.apply_to_command(&mut cmd);

    let out = crate::worktree::run_cmd_bounded(
        &mut cmd,
        "gh secret set",
        Some(clean_val.as_bytes()),
        std::time::Duration::from_secs(30),
        64 * 1024,
        64 * 1024,
    )
    .context("Failed to launch `gh secret set` (ensure GitHub CLI is installed and logged in)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("gh secret set {clean_name} failed: {stderr}");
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
            schedule: WorkflowSchedule::DailyUtc {
                hour: 2,
                minute: 30,
            },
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
        assert!(content.contains("export PROMPT="));
        assert!(content.contains("export API_BASE="));
        assert!(content.contains("gh pr create --base \"$BASE_BRANCH\""));
        assert!(content.contains("curl --fail"));
        assert!(content.contains("jq -r"));
        assert!(!content.contains("python"));
    }

    #[test]
    fn neutralizes_shell_and_yaml_injection_in_workflow_export() {
        let spec = WorkflowExportSpec {
            name: "Fix $(touch /tmp/pwn)\"\n  evil: true".into(),
            slug: "inj".into(),
            prompt: "check repo".into(),
            schedule: WorkflowSchedule::Cron("0 9 * * *\"; evil".into()),
            base_branch: "main; rm -rf /".into(),
            model: "gpt-4o".into(),
            create_pr: true,
        };
        let yaml = generate_github_actions_yaml(&spec);
        assert!(yaml.contains("cron: \"0 9 * * *\""));
        assert!(yaml.contains("BASE_BRANCH: \"main\""));
        assert!(!yaml.contains("git commit -m \"chore"));
        assert!(yaml.contains("git commit -m \"$COMMIT_MSG\""));
    }
}
