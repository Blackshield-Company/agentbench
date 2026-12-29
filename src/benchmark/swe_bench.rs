use async_trait::async_trait;
use std::collections::HashMap;
use std::path::Path;

use super::{BenchmarkResult, BenchmarkSuite, BenchmarkTask, UNGRADED_PREFIX};
use crate::error::{BenchError, BenchResult};
use crate::harness::TaskResponse;

pub struct SWEBenchSuite {
    tasks: Vec<BenchmarkTask>,
}

impl Default for SWEBenchSuite {
    fn default() -> Self {
        Self::new()
    }
}

impl SWEBenchSuite {
    pub fn new() -> Self {
        Self { tasks: vec![] }
    }

    /// Map one JSON row (SWE-bench dataset format) to a BenchmarkTask
    fn task_from_value(v: &serde_json::Value, index: usize) -> BenchmarkTask {
        BenchmarkTask {
            id: v
                .get("instance_id")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("task-{}", index)),
            task_type: "swe_bench".to_string(),
            repo: v
                .get("repo")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string()),
            base_commit: v
                .get("base_commit")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string()),
            problem_statement: v
                .get("problem_statement")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string(),
            hints: vec![],
            test_patch: v
                .get("test_patch")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string()),
            expected_files: vec![],
            metadata: HashMap::new(),
        }
    }
}

#[async_trait]
impl BenchmarkSuite for SWEBenchSuite {
    fn name(&self) -> &str {
        "swe_bench"
    }
    fn description(&self) -> &str {
        "SWE-bench: Software engineering tasks from GitHub issues (loads tasks; patches are not graded yet)"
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
                let content = tokio::fs::read_to_string(path).await.map_err(|e| {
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
                    .iter()
                    .enumerate()
                    .map(|(i, v)| Self::task_from_value(v, i))
                    .collect();
            }
            "huggingface" => {
                let rows = super::huggingface::load_dataset(
                    &config.path,
                    config.split.as_deref().unwrap_or("test"),
                    config.subset.as_deref(),
                    Some(500),
                )
                .await?;
                self.tasks = rows
                    .into_iter()
                    .enumerate()
                    .map(|(i, row)| {
                        let v = serde_json::Value::Object(row.into_iter().collect());
                        Self::task_from_value(&v, i)
                    })
                    .collect();
            }
            other => {
                return Err(crate::error::BenchError::Benchmark(format!(
                    "Unknown dataset source: '{}'. Must be 'local' or 'huggingface'",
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

        // SWE-bench grading means checking out the repo at `base_commit` inside the
        // instance's own environment, applying the model patch and the `test_patch`, and
        // running the FAIL_TO_PASS / PASS_TO_PASS tests. agentbench does not do that yet,
        // so a patch is reported as UNGRADED instead of being guessed at. Only a missing
        // patch is a real (graded) failure.
        let (validation_output, error) = match &response.patch {
            Some(patch) if !patch.trim().is_empty() => (
                Some(format!(
                    "Patch received ({} bytes) but NOT evaluated: SWE-bench grading is not implemented.",
                    patch.len()
                )),
                Some(format!(
                    "{} SWE-bench grading is not implemented; this patch was not applied or tested",
                    UNGRADED_PREFIX
                )),
            ),
            _ => (Some("No patch provided".to_string()), None),
        };
        let passed = false;

        let finished_at = chrono::Utc::now();
        let score = 0.0;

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
        let mut graded = 0;
        let mut passed = 0;
        for result in results.iter().filter(|r| !r.is_ungraded()) {
            graded += 1;
            if result.passed {
                passed += 1;
            }
        }
        if graded == 0 {
            return 0.0;
        }
        passed as f64 / graded as f64
    }
}
