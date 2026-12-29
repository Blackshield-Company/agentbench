use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Stdio;
use tokio::process::Command;

use super::{HarnessAdapter, HarnessAdapterConfig, Task, TaskResponse, ToolCall};
use crate::error::{BenchError, BenchResult};

pub struct OpenSharkHarness {
    config: Option<HarnessAdapterConfig>,
    client: Client,
    process: tokio::sync::Mutex<Option<tokio::process::Child>>,
}

impl Default for OpenSharkHarness {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenSharkHarness {
    pub fn new() -> Self {
        Self {
            config: None,
            client: Client::new(),
            process: tokio::sync::Mutex::new(None),
        }
    }
}

#[derive(Debug, Serialize)]
struct OpenSharkRequest {
    prompt: String,
    context: HashMap<String, String>,
    files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct OpenSharkResponse {
    output: String,
    patch: Option<String>,
    tool_calls: Vec<ToolCall>,
    latency_ms: u64,
    tokens_input: u64,
    tokens_output: u64,
}

#[async_trait]
impl HarnessAdapter for OpenSharkHarness {
    fn name(&self) -> &str {
        "openshark"
    }
    fn description(&self) -> &str {
        "OpenShark harness — connects to OpenShark CLI or API"
    }

    async fn init(&mut self, config: HarnessAdapterConfig) -> BenchResult<()> {
        self.config = Some(config.clone());

        // If endpoint is provided, use API mode
        // Otherwise, try to spawn OpenShark CLI process
        if config.endpoint.is_none() {
            let mut cmd = Command::new("openshark");
            cmd.arg("--server")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            match cmd.spawn() {
                Ok(child) => {
                    *self.process.lock().await = Some(child);
                    // Give it a moment to start
                    tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
                }
                Err(e) => {
                    return Err(BenchError::Harness(format!(
                        "Failed to start OpenShark process: {}. Make sure 'openshark' is in PATH or provide an endpoint.",
                        e
                    )));
                }
            }
        }

        Ok(())
    }

    async fn execute_task(&self, task: &Task) -> BenchResult<TaskResponse> {
        let config = self
            .config
            .as_ref()
            .ok_or_else(|| BenchError::Harness("Harness not initialized".to_string()))?;

        let start = std::time::Instant::now();

        let response = if let Some(endpoint) = &config.endpoint {
            // API mode
            let request_body = OpenSharkRequest {
                prompt: task.prompt.clone(),
                context: task.context.clone(),
                files: task.files.clone(),
            };

            let mut req = self
                .client
                .post(format!("{}/execute", endpoint))
                .json(&request_body);

            if let Some(key) = &config.api_key {
                req = req.header("Authorization", format!("Bearer {}", key));
            }

            let resp = req.send().await?;
            if !resp.status().is_success() {
                let text = resp.text().await.unwrap_or_default();
                return Err(BenchError::Harness(format!(
                    "OpenShark API error: {}",
                    text
                )));
            }

            let shark_resp: OpenSharkResponse = resp.json().await?;
            TaskResponse {
                task_id: task.id.clone(),
                output: shark_resp.output,
                patch: shark_resp.patch,
                tool_calls: shark_resp.tool_calls,
                metadata: HashMap::new(),
                latency_ms: shark_resp.latency_ms,
                tokens_input: shark_resp.tokens_input,
                tokens_output: shark_resp.tokens_output,
            }
        } else {
            // CLI mode — use the running process
            return Err(BenchError::Harness(
                "CLI mode not yet implemented for OpenShark. Use API endpoint.".to_string(),
            ));
        };

        let latency_ms = start.elapsed().as_millis() as u64;

        Ok(TaskResponse {
            latency_ms,
            ..response
        })
    }

    async fn health_check(&self) -> BenchResult<bool> {
        let config = match &self.config {
            Some(c) => c,
            None => return Ok(false),
        };

        if let Some(endpoint) = &config.endpoint {
            let resp = self
                .client
                .get(format!("{}/health", endpoint))
                .send()
                .await?;
            Ok(resp.status().is_success())
        } else {
            Ok(self.process.lock().await.is_some())
        }
    }

    async fn shutdown(&self) -> BenchResult<()> {
        let child = self.process.lock().await.take();
        if let Some(mut child) = child {
            stop_process(&mut child).await?;
        }
        Ok(())
    }
}

async fn stop_process(child: &mut tokio::process::Child) -> BenchResult<()> {
    let exited = child.try_wait().map_err(|e| {
        BenchError::Harness(format!("Failed to check OpenShark process status: {}", e))
    })?;
    if exited.is_none() {
        child
            .kill()
            .await
            .map_err(|e| BenchError::Harness(format!("Failed to stop OpenShark process: {}", e)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    #[test]
    fn child_process_helper() {
        if std::env::var_os("AGENTBENCH_OPENSHARK_TEST_CHILD").is_some() {
            use std::io::Write;

            println!("openshark-test-child-ready");
            std::io::stdout().flush().expect("flush readiness marker");
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }

    #[tokio::test]
    async fn stop_process_kills_and_reaps_child() {
        let mut command = Command::new(std::env::current_exe().expect("current test executable"));
        command
            .args([
                "--exact",
                "harness::openshark::tests::child_process_helper",
                "--nocapture",
            ])
            .env("AGENTBENCH_OPENSHARK_TEST_CHILD", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn().expect("spawn child test process");
        let stdout = child.stdout.take().expect("capture child stdout");
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(line) = lines.next_line().await.expect("read child output") {
                if line == "openshark-test-child-ready" {
                    return;
                }
            }
            panic!("child exited before signaling readiness");
        })
        .await
        .expect("child should signal readiness");

        tokio::time::timeout(std::time::Duration::from_secs(5), stop_process(&mut child))
            .await
            .expect("stopping the child should not hang")
            .expect("stop child process");

        assert!(child
            .try_wait()
            .expect("check reaped child status")
            .is_some());
    }
}
