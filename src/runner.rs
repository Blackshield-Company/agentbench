use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{timeout, Duration};

use crate::benchmark::{BenchmarkResult, BenchmarkRunConfig, BenchmarkSuite};
use crate::db::Database;
use crate::error::{BenchError, BenchResult};
use crate::harness::{HarnessAdapter, Task as HarnessTask, TaskResponse};
use crate::metrics::BudgetTracker;

pub struct Runner {
    db: Arc<Database>,
}

impl Runner {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    pub async fn run(
        &self,
        harness: Arc<dyn HarnessAdapter>,
        suite: &dyn BenchmarkSuite,
        config: &BenchmarkRunConfig,
        bench_config: &crate::config::BenchmarkConfig,
    ) -> BenchResult<Vec<BenchmarkResult>> {
        let tasks = suite.tasks();
        let task_count = config.max_tasks.unwrap_or(tasks.len()).min(tasks.len());
        if task_count == 0 {
            return Err(BenchError::Benchmark(format!(
                "Benchmark suite '{}' has no tasks to run",
                suite.name()
            )));
        }
        let tasks_to_run = &tasks[..task_count];

        let run_id = uuid::Uuid::new_v4().to_string();
        let started_at = chrono::Utc::now();

        self.db
            .create_run(&run_id, &config.harness_name, suite.name(), started_at)?;

        let max_workers = bench_config.runner.max_workers.max(1);
        let semaphore = Arc::new(Semaphore::new(max_workers));
        let timeout_secs = bench_config.runner.timeout_secs;
        let retries = bench_config.runner.retries;

        // Budget tracking (optional — no budget config means no limit)
        let mut budget_tracker: Option<BudgetTracker> = None;

        // Phase 1: Execute tasks concurrently to get responses
        let mut workers = JoinSet::new();
        let mut worker_indices = HashMap::new();

        for (task_index, task) in tasks_to_run.iter().enumerate() {
            let permit = semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| BenchError::TaskExecution(format!("Semaphore closed: {}", e)))?;
            let task = task.clone();
            let harness_task = HarnessTask {
                id: task.id.clone(),
                task_type: task.task_type.clone(),
                prompt: task.problem_statement.clone(),
                context: task.metadata.clone(),
                files: task.expected_files.clone(),
                expected_output: None,
            };
            let harness = harness.clone();
            let harness_name = config.harness_name.clone();

            let handle = workers.spawn(async move {
                let result = Self::execute_with_retry(
                    harness.as_ref(),
                    &harness_task,
                    &task,
                    &harness_name,
                    timeout_secs,
                    retries,
                )
                .await;

                drop(permit);
                (task_index, result)
            });
            worker_indices.insert(handle.id(), task_index);
        }

        // Phase 2: Collect responses and validate serially (suite.validate is &self)
        let mut results = vec![];
        while let Some(joined) = workers.join_next().await {
            let (task_index, response_result) = match joined {
                Ok(result) => result,
                Err(error) => {
                    let task_index = worker_indices.get(&error.id()).copied().ok_or_else(|| {
                        BenchError::TaskExecution(
                            "Worker completed without a task mapping".to_string(),
                        )
                    })?;
                    let message = if error.is_panic() {
                        "Harness worker panicked"
                    } else {
                        "Harness worker was cancelled"
                    };
                    (
                        task_index,
                        Err(BenchError::TaskExecution(format!("{}: {}", message, error))),
                    )
                }
            };
            let task = tasks_to_run.get(task_index).ok_or_else(|| {
                BenchError::TaskExecution(format!("Invalid worker task index {}", task_index))
            })?;
            let task_id = task.id.clone();
            let result = match response_result {
                Ok(response) => suite.validate(task, &response).await,
                Err(e) => Ok(BenchmarkResult {
                    task_id: task_id.clone(),
                    harness_name: config.harness_name.clone(),
                    benchmark_name: suite.name().to_string(),
                    passed: false,
                    score: 0.0,
                    response: TaskResponse {
                        task_id: String::new(),
                        output: String::new(),
                        patch: None,
                        tool_calls: vec![],
                        metadata: Default::default(),
                        latency_ms: 0,
                        tokens_input: 0,
                        tokens_output: 0,
                    },
                    validation_output: None,
                    error: Some(e.to_string()),
                    started_at: chrono::Utc::now(),
                    finished_at: chrono::Utc::now(),
                }),
            };

            match result {
                Ok(mut r) => {
                    // Ensure harness_name matches the actual harness used
                    r.harness_name = config.harness_name.clone();
                    if let Some(model) = &bench_config.harness.model {
                        r.response
                            .metadata
                            .entry("model".to_string())
                            .or_insert_with(|| model.clone());
                    }
                    // Track cost if budget is configured
                    if let Some(ref mut tracker) = budget_tracker {
                        let model = r
                            .response
                            .metadata
                            .get("model")
                            .map(|s| s.as_str())
                            .unwrap_or("");
                        let cost = crate::metrics::get_cost_model(model)
                            .map(|cm| {
                                cm.estimate(r.response.tokens_input, r.response.tokens_output)
                            })
                            .unwrap_or(0.0);
                        tracker.add_cost(cost);
                    }
                    self.db.save_result(&run_id, &r)?;
                    results.push(r);
                }
                Err(e) => {
                    let fallback = BenchmarkResult {
                        task_id,
                        harness_name: config.harness_name.clone(),
                        benchmark_name: suite.name().to_string(),
                        passed: false,
                        score: 0.0,
                        response: TaskResponse {
                            task_id: String::new(),
                            output: String::new(),
                            patch: None,
                            tool_calls: vec![],
                            metadata: Default::default(),
                            latency_ms: 0,
                            tokens_input: 0,
                            tokens_output: 0,
                        },
                        validation_output: None,
                        error: Some(e.to_string()),
                        started_at: chrono::Utc::now(),
                        finished_at: chrono::Utc::now(),
                    };
                    self.db.save_result(&run_id, &fallback)?;
                    results.push(fallback);
                }
            }
        }

        let finished_at = chrono::Utc::now();
        let aggregate = suite.aggregate_score(&results);
        self.db
            .finish_run(&run_id, finished_at, aggregate, results.len())?;

        // Log budget alerts if any
        if let Some(tracker) = budget_tracker {
            for alert in &tracker.alerts {
                tracing::warn!("{}", alert);
            }
        }

        Ok(results)
    }

    async fn execute_with_retry(
        harness: &dyn HarnessAdapter,
        harness_task: &HarnessTask,
        _benchmark_task: &crate::benchmark::BenchmarkTask,
        _harness_name: &str,
        timeout_secs: u64,
        retries: u32,
    ) -> BenchResult<TaskResponse> {
        let mut last_error = None;

        for _attempt in 0..=retries {
            let result = timeout(
                Duration::from_secs(timeout_secs),
                harness.execute_task(harness_task),
            )
            .await;

            match result {
                Ok(Ok(response)) => {
                    return Ok(response);
                }
                Ok(Err(e)) => {
                    last_error = Some(e);
                }
                Err(_) => {
                    last_error = Some(BenchError::TaskExecution(format!(
                        "Timeout after {}s",
                        timeout_secs
                    )));
                }
            }
        }

        Err(last_error
            .unwrap_or_else(|| BenchError::TaskExecution("All retries exhausted".to_string())))
    }
}
