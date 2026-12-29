#![cfg(unix)]

use agentbench::benchmark::terminal_bench::TerminalBenchSuite;
use agentbench::benchmark::{BenchmarkResult, BenchmarkSuite, BenchmarkTask};
use agentbench::harness::TaskResponse;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

fn task(expected_output: &str) -> BenchmarkTask {
    BenchmarkTask {
        id: "terminal-task".into(),
        task_type: "terminal_bench".into(),
        repo: None,
        base_commit: None,
        problem_statement: String::new(),
        hints: vec![],
        test_patch: None,
        expected_files: vec![],
        metadata: HashMap::from([
            ("expected_output".into(), expected_output.into()),
            ("timeout_secs".into(), "5".into()),
        ]),
    }
}

async fn validate_script(script: &str, expected_output: &str) -> BenchmarkResult {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("command");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).unwrap();

    let response = TaskResponse {
        task_id: "terminal-task".into(),
        output: path.to_string_lossy().into_owned(),
        patch: None,
        tool_calls: vec![],
        metadata: HashMap::new(),
        latency_ms: 0,
        tokens_input: 0,
        tokens_output: 0,
    };
    TerminalBenchSuite::new()
        .validate(&task(expected_output), &response)
        .await
        .unwrap()
}

#[tokio::test]
async fn matching_stdout_cannot_hide_a_nonzero_exit() {
    let result = validate_script("printf expected-marker\nexit 7", "expected-marker").await;
    assert!(!result.passed);
    assert_eq!(result.score, 0.0);
}

#[tokio::test]
async fn expected_output_must_be_on_stdout() {
    let result = validate_script("printf expected-marker >&2", "expected-marker").await;
    assert!(!result.passed);
    assert!(result
        .validation_output
        .as_deref()
        .unwrap_or("")
        .contains("expected-marker"));
}

#[tokio::test]
async fn successful_command_with_matching_stdout_passes() {
    let result = validate_script("printf expected-marker", "expected-marker").await;
    assert!(result.passed);
    assert_eq!(result.score, 1.0);
}
