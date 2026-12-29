use agentbench::config::BenchmarkConfig;
use std::path::PathBuf;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_load_sample_benchmark_config() {
    let path = project_root().join("benches/sample-benchmark.yml");
    let config = BenchmarkConfig::from_file(&path);
    assert!(
        config.is_ok(),
        "Failed to load sample benchmark: {:?}",
        config.err()
    );

    let config = config.unwrap();
    assert_eq!(config.name, "AgentBench Sample");
    assert_eq!(config.benchmark_type, "swe_bench");
    assert_eq!(config.dataset.source, "local");
    assert_eq!(config.harness.adapter, "generic");
    assert_eq!(config.runner.max_workers, 2);
    assert_eq!(config.runner.timeout_secs, 60);
}

#[test]
fn test_load_config_file_not_found() {
    let path = project_root().join("benches/nonexistent.yml");
    let result = BenchmarkConfig::from_file(&path);
    assert!(result.is_err());
}

#[test]
fn test_load_config_invalid_yaml() {
    let tmpdir = std::env::temp_dir();
    let path = tmpdir.join("invalid-bench.yml");
    std::fs::write(&path, "this is not: valid: yaml: [").unwrap();
    let result = BenchmarkConfig::from_file(&path);
    assert!(result.is_err());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn test_load_config_rejects_unknown_fields() {
    let content = std::fs::read_to_string(project_root().join("benches/sample-benchmark.yml"))
        .unwrap()
        .replace("api_key: null", "api-key: secret");
    let error = serde_yaml::from_str::<BenchmarkConfig>(&content)
        .err()
        .unwrap();
    assert!(error.to_string().contains("unknown field `api-key`"));
}

fn valid_config() -> BenchmarkConfig {
    serde_yaml::from_str(
        r#"
name: Valid benchmark
description: Validation fixture
benchmark_type: swe_bench
dataset:
  source: huggingface
  path: example/dataset
  split: null
  subset: null
  filter: null
harness:
  name: mock
  adapter: mock
  endpoint: null
  api_key: null
  model: null
  extra: null
runner:
  max_workers: 1
  timeout_secs: 1
  retries: 0
  docker_image: null
  env: null
scoring:
  metric: pass_rate
  thresholds: null
"#,
    )
    .unwrap()
}

fn assert_config_error(config: &BenchmarkConfig, expected: &str) {
    match config.validate() {
        Err(agentbench::error::BenchError::Config(message)) => assert_eq!(message, expected),
        other => panic!("expected config error {expected:?}, got {other:?}"),
    }
}

#[test]
fn validation_rejects_blank_names_and_unknown_benchmark_types() {
    let mut config = valid_config();
    config.name = " \t ".to_string();
    assert_config_error(&config, "Benchmark 'name' cannot be empty");

    config.name = "Valid".to_string();
    config.benchmark_type = "SWE_BENCH".to_string();
    assert_config_error(
        &config,
        "Unknown benchmark_type: 'SWE_BENCH'. Must be one of: [\"swe_bench\", \"terminal_bench\", \"livecodebench\"]",
    );
}

#[test]
fn validation_requires_positive_worker_and_timeout_limits() {
    let mut config = valid_config();
    config.runner.max_workers = 0;
    assert_config_error(&config, "runner.max_workers must be at least 1");

    config.runner.max_workers = 1;
    config.runner.timeout_secs = 0;
    assert_config_error(&config, "runner.timeout_secs must be greater than 0");

    config.runner.timeout_secs = 1;
    assert!(config.validate().is_ok());
}

#[test]
fn validation_checks_existence_only_for_local_datasets() {
    let directory = tempfile::tempdir().unwrap();
    let dataset_path = directory.path().join("missing.json");
    let mut config = valid_config();
    assert!(config.validate().is_ok());

    config.dataset.source = "local".to_string();
    config.dataset.path = dataset_path.to_string_lossy().into_owned();
    assert_config_error(
        &config,
        &format!(
            "Local dataset path does not exist: {}",
            dataset_path.display()
        ),
    );

    std::fs::write(&dataset_path, "[]").unwrap();
    assert!(config.validate().is_ok());
}
