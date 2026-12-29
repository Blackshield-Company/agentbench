use async_trait::async_trait;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use tokio::fs;
use tokio::process::Command;
use tokio::time::{timeout, Duration};

use super::{BenchmarkResult, BenchmarkSuite, BenchmarkTask};
use crate::error::{BenchError, BenchResult};
use crate::harness::TaskResponse;

pub struct LiveCodeBenchSuite {
    tasks: Vec<BenchmarkTask>,
}

impl Default for LiveCodeBenchSuite {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveCodeBenchSuite {
    pub fn new() -> Self {
        Self { tasks: vec![] }
    }

    /// Validate code by writing it to a temp file and running tests
    async fn validate_code(
        &self,
        task: &BenchmarkTask,
        code: &str,
        timeout_secs: u64,
    ) -> BenchResult<(bool, String)> {
        // Create temp directory
        let temp_dir = tempfile::tempdir()?;
        let temp_path = temp_dir.path();

        // Determine language from metadata
        let language = task
            .metadata
            .get("language")
            .map(|s| s.as_str())
            .unwrap_or("python");

        // Write the code to a file
        let (_code_file, run_cmd) = match language {
            "python" => {
                let file = temp_path.join("solution.py");
                fs::write(&file, code).await?;
                (file, vec!["python", "-m", "py_compile", "solution.py"])
            }
            "rust" => {
                let file = temp_path.join("solution.rs");
                fs::write(&file, code).await?;
                (file, vec!["rustc", "--edition", "2021", "solution.rs"])
            }
            "javascript" | "js" => {
                let file = temp_path.join("solution.js");
                fs::write(&file, code).await?;
                (file, vec!["node", "--check", "solution.js"])
            }
            _ => {
                return Err(BenchError::Benchmark(format!(
                    "Unsupported language: {}",
                    language
                )))
            }
        };

        // Run compilation/syntax check
        let mut cmd = Command::new(run_cmd[0]);
        cmd.args(&run_cmd[1..])
            .current_dir(temp_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let compile_result = timeout(Duration::from_secs(timeout_secs), cmd.output()).await;

        let compile_ok = match compile_result {
            Ok(Ok(output)) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if !output.status.success() {
                    return Ok((false, format!("Compilation failed:\n{}", stderr)));
                }
                true
            }
            Ok(Err(e)) => {
                return Err(BenchError::TaskExecution(format!(
                    "Compilation execution failed: {}",
                    e
                )))
            }
            Err(_) => {
                return Err(BenchError::TaskExecution(format!(
                    "Compilation timeout after {}s",
                    timeout_secs
                )))
            }
        };

        // Run tests if test code is provided
        if let Some(test_code) = &task.test_patch {
            let mut test_cmd = match language {
                "python" => {
                    let test_file = temp_path.join("test_solution.py");
                    fs::write(&test_file, test_code).await?;
                    let mut cmd = Command::new("python");
                    cmd.args(["-m", "pytest", "test_solution.py", "-v"]);
                    cmd
                }
                "rust" => {
                    let test_file = temp_path.join("test_solution.rs");
                    fs::write(&test_file, test_code).await?;
                    let test_binary =
                        temp_path.join(format!("test_solution{}", std::env::consts::EXE_SUFFIX));
                    let mut compile_cmd = Command::new("rustc");
                    compile_cmd
                        .args(["--edition", "2021", "--test", "test_solution.rs", "-o"])
                        .arg(&test_binary)
                        .current_dir(temp_path)
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .kill_on_drop(true);
                    match timeout(Duration::from_secs(timeout_secs), compile_cmd.output()).await {
                        Ok(Ok(output)) if !output.status.success() => {
                            return Ok((
                                false,
                                format!(
                                    "Test compilation failed:\n{}",
                                    String::from_utf8_lossy(&output.stderr)
                                ),
                            ));
                        }
                        Ok(Ok(_)) => {}
                        Ok(Err(e)) => {
                            return Err(BenchError::TaskExecution(format!(
                                "Test compilation execution failed: {}",
                                e
                            )));
                        }
                        Err(_) => {
                            return Err(BenchError::TaskExecution(format!(
                                "Test compilation timeout after {}s",
                                timeout_secs
                            )));
                        }
                    }
                    Command::new(test_binary)
                }
                "javascript" | "js" => {
                    let test_file = temp_path.join("test_solution.js");
                    fs::write(&test_file, test_code).await?;
                    let mut cmd = Command::new("node");
                    cmd.arg("test_solution.js");
                    cmd
                }
                _ => {
                    return Err(BenchError::Benchmark(format!(
                        "Unsupported language: {}",
                        language
                    )));
                }
            };
            test_cmd
                .current_dir(temp_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            let test_result = timeout(Duration::from_secs(timeout_secs), test_cmd.output()).await;

            match test_result {
                Ok(Ok(output)) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    let combined = format!("{stdout}\n{stderr}");
                    let passed = output.status.success();
                    Ok((passed && compile_ok, combined))
                }
                Ok(Err(e)) => Err(BenchError::TaskExecution(format!(
                    "Test execution failed: {}",
                    e
                ))),
                Err(_) => Err(BenchError::TaskExecution(format!(
                    "Test timeout after {}s",
                    timeout_secs
                ))),
            }
        } else {
            // No tests — just compilation success
            Ok((compile_ok, "Compilation successful".to_string()))
        }
    }
}

#[async_trait]
impl BenchmarkSuite for LiveCodeBenchSuite {
    fn name(&self) -> &str {
        "livecodebench"
    }
    fn description(&self) -> &str {
        "LiveCodeBench: Live coding competition problems"
    }
    fn task_count(&self) -> usize {
        self.tasks.len()
    }

    async fn load_tasks(&mut self, config: &crate::config::DatasetConfig) -> BenchResult<()> {
        match config.source.as_str() {
            "local" => {
                let path = Path::new(&config.path);
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    return Err(BenchError::Benchmark(format!(
                        "Unsupported dataset format for '{}': expected a .json file",
                        config.path
                    )));
                }
                let content = fs::read_to_string(path).await.map_err(|e| {
                    BenchError::Benchmark(format!(
                        "Failed to read dataset '{}': {}",
                        config.path, e
                    ))
                })?;
                let raw: Vec<serde_json::Value> = serde_json::from_str(&content).map_err(|e| {
                    BenchError::Benchmark(format!(
                        "Failed to parse dataset '{}' as a JSON array: {}",
                        config.path, e
                    ))
                })?;
                self.tasks = raw
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| BenchmarkTask {
                        id: v
                            .get("id")
                            .and_then(|s| s.as_str())
                            .unwrap_or(&format!("task-{}", i))
                            .to_string(),
                        task_type: "livecodebench".to_string(),
                        repo: None,
                        base_commit: None,
                        problem_statement: v
                            .get("problem")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string(),
                        hints: vec![],
                        test_patch: v
                            .get("test_code")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string()),
                        expected_files: vec![],
                        metadata: {
                            let mut m = HashMap::new();
                            if let Some(lang) = v.get("language").and_then(|s| s.as_str()) {
                                m.insert("language".to_string(), lang.to_string());
                            }
                            if let Some(timeout) = v.get("timeout_secs").and_then(|s| s.as_u64()) {
                                m.insert("timeout_secs".to_string(), timeout.to_string());
                            }
                            m
                        },
                    })
                    .collect();
            }
            "huggingface" => {
                return Err(crate::error::BenchError::Benchmark(
                    "HuggingFace loading is only supported for swe_bench. Download the dataset locally and use source: local".to_string()
                ));
            }
            other => {
                return Err(crate::error::BenchError::Benchmark(format!(
                    "Unknown dataset source: '{}'. Must be 'local'",
                    other
                )));
            }
        }
        if self.tasks.is_empty() {
            return Err(BenchError::Benchmark(format!(
                "Dataset '{}' loaded 0 tasks",
                config.path
            )));
        }
        Ok(())
    }

    fn tasks(&self) -> &[BenchmarkTask] {
        &self.tasks
    }

    async fn validate(
        &self,
        task: &BenchmarkTask,
        response: &TaskResponse,
    ) -> BenchResult<BenchmarkResult> {
        let started_at = chrono::Utc::now();

        let timeout_secs = task
            .metadata
            .get("timeout_secs")
            .and_then(|s| s.parse().ok())
            .unwrap_or(60);

        let (passed, validation_output, error) = match self
            .validate_code(task, &response.output, timeout_secs)
            .await
        {
            Ok((passed, output)) => (passed, Some(output), None),
            Err(e) => (false, Some(e.to_string()), Some(e.to_string())),
        };

        let finished_at = chrono::Utc::now();
        let score = if passed { 1.0 } else { 0.0 };

        Ok(BenchmarkResult {
            task_id: task.id.clone(),
            harness_name: "generic".to_string(),
            benchmark_name: self.name().to_string(),
            passed,
            score,
            response: response.clone(),
            validation_output,
            error,
            started_at,
            finished_at,
        })
    }

    fn aggregate_score(&self, results: &[BenchmarkResult]) -> f64 {
        if results.is_empty() {
            return 0.0;
        }
        results.iter().map(|r| r.score).sum::<f64>() / results.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task_with_tests(language: &str, test_code: &str) -> BenchmarkTask {
        BenchmarkTask {
            id: "task-1".to_string(),
            task_type: "livecodebench".to_string(),
            repo: None,
            base_commit: None,
            problem_statement: String::new(),
            hints: vec![],
            test_patch: Some(test_code.to_string()),
            expected_files: vec![],
            metadata: HashMap::from([("language".to_string(), language.to_string())]),
        }
    }

    #[tokio::test]
    async fn runs_javascript_tests_with_node() {
        let task = task_with_tests(
            "javascript",
            "const assert = require('assert');\nconst { add } = require('./solution');\nassert.strictEqual(add(1, 2), 3);\n",
        );
        let code = "function add(a, b) { return a + b; }\nmodule.exports = { add };\n";

        let (passed, output) = LiveCodeBenchSuite::new()
            .validate_code(&task, code, 10)
            .await
            .expect("JavaScript validation should execute");

        assert!(passed, "{output}");
    }

    #[tokio::test]
    async fn runs_rust_tests_with_rustc() {
        let task = task_with_tests(
            "rust",
            "#[path = \"solution.rs\"]\nmod solution;\n\n#[test]\nfn adds_numbers() {\n    assert_eq!(solution::add(1, 2), 3);\n}\n",
        );
        let code = "pub fn add(a: i32, b: i32) -> i32 { a + b }\nfn main() {}\n";

        let (passed, output) = LiveCodeBenchSuite::new()
            .validate_code(&task, code, 10)
            .await
            .expect("Rust validation should execute");

        assert!(passed, "{output}");
    }
}
