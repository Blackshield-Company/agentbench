use agentbench::benchmark::livecodebench::LiveCodeBenchSuite;
use agentbench::benchmark::swe_bench::SWEBenchSuite;
use agentbench::benchmark::terminal_bench::TerminalBenchSuite;
use agentbench::benchmark::{BenchmarkRunConfig, BenchmarkSuite};
use agentbench::config::{BenchmarkConfig, DatasetConfig};
use agentbench::db::Database;
use agentbench::harness::mock::MockHarness;
use agentbench::harness::{HarnessAdapter, HarnessAdapterConfig, Task, TaskResponse};
use agentbench::runner::Runner;
use std::path::PathBuf;
use std::sync::Arc;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn make_dataset_config(path: &str) -> DatasetConfig {
    DatasetConfig {
        source: "local".to_string(),
        path: project_root().join(path).to_string_lossy().to_string(),
        split: None,
        subset: None,
        filter: None,
    }
}

fn make_bench_config(bench_type: &str, dataset: DatasetConfig) -> BenchmarkConfig {
    BenchmarkConfig {
        name: "test".to_string(),
        description: "test".to_string(),
        benchmark_type: bench_type.to_string(),
        dataset,
        harness: agentbench::config::HarnessConfig {
            name: "mock".to_string(),
            adapter: "mock".to_string(),
            endpoint: None,
            api_key: None,
            model: None,
            extra: None,
        },
        runner: agentbench::config::RunnerConfig {
            max_workers: 2,
            timeout_secs: 10,
            retries: 0,
            docker_image: None,
            env: None,
        },
        scoring: agentbench::config::ScoringConfig {
            metric: "pass_rate".to_string(),
            thresholds: None,
        },
    }
}

async fn make_mock_harness() -> Arc<dyn HarnessAdapter> {
    let mut h = MockHarness::new();
    h.init(HarnessAdapterConfig {
        name: "mock".to_string(),
        endpoint: None,
        api_key: None,
        model: None,
        extra: Default::default(),
    })
    .await
    .unwrap();
    Arc::new(h)
}

struct CommandHarness;

#[async_trait::async_trait]
impl HarnessAdapter for CommandHarness {
    fn name(&self) -> &str {
        "command"
    }
    fn description(&self) -> &str {
        "test double"
    }
    async fn init(&mut self, _config: HarnessAdapterConfig) -> agentbench::error::BenchResult<()> {
        Ok(())
    }
    async fn execute_task(&self, task: &Task) -> agentbench::error::BenchResult<TaskResponse> {
        Ok(TaskResponse {
            task_id: task.id.clone(),
            output: task.prompt.clone(),
            patch: None,
            tool_calls: vec![],
            metadata: Default::default(),
            latency_ms: 0,
            tokens_input: 0,
            tokens_output: 0,
        })
    }
    async fn health_check(&self) -> agentbench::error::BenchResult<bool> {
        Ok(true)
    }
    async fn shutdown(&self) -> agentbench::error::BenchResult<()> {
        Ok(())
    }
}

#[tokio::test]
async fn test_runner_swe_bench() {
    let db = Arc::new(Database::open_in_memory().unwrap());
    let runner = Runner::new(db);
    let harness = make_mock_harness().await;

    let mut suite = SWEBenchSuite::new();
    let dataset = make_dataset_config("data/swe-bench-sample.json");
    suite.load_tasks(&dataset).await.unwrap();

    let run_config = BenchmarkRunConfig {
        harness_name: "mock".to_string(),
        max_tasks: Some(3),
        shuffle: false,
        seed: None,
    };

    let bench_config = make_bench_config("swe_bench", dataset);
    let results = runner
        .run(harness, &suite, &run_config, &bench_config)
        .await
        .unwrap();

    assert_eq!(results.len(), 3);
    // SWE-bench grading is not implemented: a patch must never count as a pass,
    // it is reported as ungraded instead.
    assert!(results.iter().all(|r| !r.passed && r.is_ungraded()));
}

#[tokio::test]
async fn test_runner_terminal_bench() {
    let db = Arc::new(Database::open_in_memory().unwrap());
    let runner = Runner::new(db);
    let harness = make_mock_harness().await;

    let mut suite = TerminalBenchSuite::new();
    let dataset = make_dataset_config("data/terminal-bench-sample.json");
    suite.load_tasks(&dataset).await.unwrap();

    let run_config = BenchmarkRunConfig {
        harness_name: "mock".to_string(),
        max_tasks: Some(2),
        shuffle: false,
        seed: None,
    };

    let bench_config = make_bench_config("terminal_bench", dataset);
    let results = runner
        .run(harness, &suite, &run_config, &bench_config)
        .await
        .unwrap();

    assert_eq!(results.len(), 2);
    // Mock harness output won't match expected commands, so all fail
    assert!(results.iter().all(|r| !r.passed));
}

#[tokio::test]
async fn test_runner_livecodebench() {
    let db = Arc::new(Database::open_in_memory().unwrap());
    let runner = Runner::new(db);
    let harness = make_mock_harness().await;

    let mut suite = LiveCodeBenchSuite::new();
    let dataset = make_dataset_config("data/livecodebench-sample.json");
    suite.load_tasks(&dataset).await.unwrap();

    let run_config = BenchmarkRunConfig {
        harness_name: "mock".to_string(),
        max_tasks: Some(2),
        shuffle: false,
        seed: None,
    };

    let bench_config = make_bench_config("livecodebench", dataset);
    let results = runner
        .run(harness, &suite, &run_config, &bench_config)
        .await
        .unwrap();

    assert_eq!(results.len(), 2);
    // Mock harness output is not valid Python, so compilation fails
    assert!(results.iter().all(|r| !r.passed));
}

#[tokio::test]
async fn configured_model_is_preserved_for_cost_accounting() {
    let db = Arc::new(Database::open_in_memory().unwrap());
    let runner = Runner::new(db);
    let harness = make_mock_harness().await;
    let mut suite = SWEBenchSuite::new();
    let dataset = make_dataset_config("data/swe-bench-sample.json");
    suite.load_tasks(&dataset).await.unwrap();
    let run_config = BenchmarkRunConfig {
        harness_name: "mock".to_string(),
        max_tasks: Some(1),
        shuffle: false,
        seed: None,
    };
    let mut bench_config = make_bench_config("swe_bench", dataset);
    bench_config.harness.model = Some("gpt-4o".to_string());

    let results = runner
        .run(harness, &suite, &run_config, &bench_config)
        .await
        .unwrap();

    let response = &results[0].response;
    assert_eq!(
        response.metadata.get("model").map(String::as_str),
        Some("gpt-4o")
    );
    let metrics = agentbench::metrics::RunMetrics::from_results(&results);
    let expected_cost = agentbench::metrics::get_cost_model("gpt-4o")
        .unwrap()
        .estimate(response.tokens_input, response.tokens_output);
    assert!(expected_cost > 0.0);
    assert_eq!(metrics.total_cost_usd, expected_cost);
}

#[cfg(unix)]
#[tokio::test]
async fn duplicate_task_ids_are_validated_against_their_own_task() {
    let dir = tempfile::tempdir().unwrap();
    let dataset_path = dir.path().join("duplicates.json");
    std::fs::write(
        &dataset_path,
        r#"[
            {"id":"duplicate","prompt":"echo first","expected_output":"first"},
            {"id":"duplicate","prompt":"echo second","expected_output":"second"}
        ]"#,
    )
    .unwrap();
    let dataset = DatasetConfig {
        source: "local".into(),
        path: dataset_path.to_string_lossy().into_owned(),
        split: None,
        subset: None,
        filter: None,
    };
    let mut suite = TerminalBenchSuite::new();
    suite.load_tasks(&dataset).await.unwrap();
    let config = BenchmarkRunConfig {
        harness_name: "command".into(),
        max_tasks: None,
        shuffle: false,
        seed: None,
    };
    let runner = Runner::new(Arc::new(Database::open_in_memory().unwrap()));

    let mut results = runner
        .run(
            Arc::new(CommandHarness),
            &suite,
            &config,
            &make_bench_config("terminal_bench", dataset),
        )
        .await
        .unwrap();

    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|result| result.passed));
    results.sort_by(|a, b| a.response.output.cmp(&b.response.output));
    assert_eq!(results[0].validation_output.as_deref(), Some("first"));
    assert_eq!(results[1].validation_output.as_deref(), Some("second"));
}
