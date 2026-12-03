//! A command that times out must be killed, not left running in the background.

use agentbench::benchmark::{terminal_bench::TerminalBenchSuite, BenchmarkSuite, BenchmarkTask};
use agentbench::harness::TaskResponse;
use std::collections::HashMap;
use std::time::Duration;

fn running(pattern: &str) -> String {
    let out = std::process::Command::new("pgrep")
        .args(["-f", pattern])
        .output()
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[cfg(unix)]
#[tokio::test]
async fn timed_out_terminal_command_is_killed() {
    // Unusual duration so pgrep only matches this test's child.
    let cmd = "sleep 4242.17";
    let suite = TerminalBenchSuite::new();
    let mut metadata = HashMap::new();
    metadata.insert("timeout_secs".to_string(), "1".to_string());
    let task = BenchmarkTask {
        id: "timeout-task".into(),
        task_type: "terminal_bench".into(),
        repo: None,
        base_commit: None,
        problem_statement: String::new(),
        hints: vec![],
        test_patch: None,
        expected_files: vec![],
        metadata,
    };
    let response = TaskResponse {
        task_id: task.id.clone(),
        output: cmd.into(),
        patch: None,
        tool_calls: vec![],
        metadata: HashMap::new(),
        latency_ms: 0,
        tokens_input: 0,
        tokens_output: 0,
    };

    let result = suite.validate(&task, &response).await.unwrap();
    assert!(!result.passed);
    assert!(result
        .validation_output
        .as_deref()
        .unwrap_or("")
        .contains("timeout"));

    // Give the kill a moment to land.
    let mut alive = running(cmd);
    for _ in 0..20 {
        if alive.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        alive = running(cmd);
    }
    if !alive.is_empty() {
        let _ = std::process::Command::new("pkill")
            .args(["-f", cmd])
            .status();
    }
    assert!(
        alive.is_empty(),
        "timed-out command still running: pid {alive}"
    );
}
