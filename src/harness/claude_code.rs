use async_trait::async_trait;
use std::collections::HashMap;
use std::process::Stdio;
use tokio::process::Command;

use super::{HarnessAdapter, HarnessAdapterConfig, Task, TaskResponse};
use crate::error::{BenchError, BenchResult};

pub struct ClaudeCodeHarness {
    config: Option<HarnessAdapterConfig>,
    workspace_dir: Option<String>,
}

impl Default for ClaudeCodeHarness {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeCodeHarness {
    pub fn new() -> Self {
        Self {
            config: None,
            workspace_dir: None,
        }
    }
}

#[async_trait]
impl HarnessAdapter for ClaudeCodeHarness {
    fn name(&self) -> &str {
        "claude_code"
    }
    fn description(&self) -> &str {
        "Claude Code harness — runs Claude Code CLI in a workspace"
    }

    async fn init(&mut self, config: HarnessAdapterConfig) -> BenchResult<()> {
        self.config = Some(config.clone());

        // Set up workspace directory
        let workspace = config
            .extra
            .get("workspace_dir")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                std::env::temp_dir()
                    .join("agentbench-claude-code")
                    .to_string_lossy()
                    .to_string()
            });

        tokio::fs::create_dir_all(&workspace).await?;
        self.workspace_dir = Some(workspace);
        Ok(())
    }

    async fn execute_task(&self, task: &Task) -> BenchResult<TaskResponse> {
        let config = self
            .config
            .as_ref()
            .ok_or_else(|| BenchError::Harness("Claude Code not initialized".to_string()))?;

        let workspace = self
            .workspace_dir
            .as_ref()
            .ok_or_else(|| BenchError::Harness("No workspace configured".to_string()))?;

        let start = std::time::Instant::now();

        // Build the prompt file
        // One prompt file per task, so concurrent workers don't overwrite
        // each other's prompt.
        let prompt_path = prompt_path(workspace, &task.id);
        tokio::fs::write(&prompt_path, &task.prompt).await?;

        // Run Claude Code with the prompt
        let mut cmd = Command::new("claude");
        cmd.arg("code")
            .arg("--prompt")
            .arg(&prompt_path)
            .arg("--workspace")
            .arg(workspace)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(model) = &config.model {
            cmd.arg("--model").arg(model);
        }

        let output = cmd.output().await?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let combined = format!("{stdout}\n{stderr}");
        ensure_cli_success(&output.status, &combined)?;

        let latency_ms = start.elapsed().as_millis() as u64;

        // Extract patch from output
        let patch = extract_patch_from_claude_output(&combined);

        Ok(TaskResponse {
            task_id: task.id.clone(),
            output: combined,
            patch,
            tool_calls: vec![],
            metadata: HashMap::new(),
            latency_ms,
            tokens_input: 0,
            tokens_output: 0,
        })
    }

    async fn health_check(&self) -> BenchResult<bool> {
        match Command::new("claude").arg("--version").output().await {
            Ok(output) => Ok(output.status.success()),
            Err(_) => Ok(false),
        }
    }

    async fn shutdown(&self) -> BenchResult<()> {
        Ok(())
    }
}

fn prompt_path(workspace: &str, task_id: &str) -> std::path::PathBuf {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let safe_id: String = task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut hasher = DefaultHasher::new();
    task_id.hash(&mut hasher);
    std::path::Path::new(workspace).join(format!("prompt-{}-{:016x}.txt", safe_id, hasher.finish()))
}

fn ensure_cli_success(status: &std::process::ExitStatus, output: &str) -> BenchResult<()> {
    if status.success() {
        return Ok(());
    }
    Err(BenchError::Harness(format!(
        "Claude Code CLI failed with {}: {}",
        status,
        output.trim()
    )))
}

fn extract_patch_from_claude_output(text: &str) -> Option<String> {
    // Claude Code often outputs patches in code blocks
    if let Some(start) = text.find("```diff") {
        let patch_start = start + 7;
        let patch_end = text[patch_start..]
            .find("```")
            .unwrap_or(text.len() - patch_start);
        Some(
            text[patch_start..patch_start + patch_end]
                .trim()
                .to_string(),
        )
    } else if let Some(start) = text.find("diff --git") {
        let patch = &text[start..];
        let end = patch.find("\n\n").unwrap_or(patch.len());
        Some(patch[..end].to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn unsuccessful_status() -> std::process::ExitStatus {
        std::process::Command::new("cmd")
            .args(["/C", "exit 9"])
            .status()
            .expect("failed exit status")
    }

    #[cfg(not(windows))]
    fn unsuccessful_status() -> std::process::ExitStatus {
        std::process::Command::new("sh")
            .args(["-c", "exit 9"])
            .status()
            .expect("failed exit status")
    }

    #[test]
    fn prompt_paths_distinguish_ids_with_the_same_sanitized_form() {
        let first = prompt_path("workspace", "task/a");
        let second = prompt_path("workspace", "task?a");

        assert_ne!(first, second);
        assert_eq!(first, prompt_path("workspace", "task/a"));
    }

    #[test]
    fn nonzero_cli_exit_is_an_error() {
        let error = ensure_cli_success(&unsuccessful_status(), "authentication failed")
            .expect_err("a failed CLI invocation must fail");

        assert!(error.to_string().contains("authentication failed"));
        assert!(error.to_string().contains('9'));
    }
}
