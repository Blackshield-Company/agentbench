use agentbench::benchmark::BenchmarkResult;
use agentbench::harness::TaskResponse;
use agentbench::metrics::RunMetrics;
use agentbench::report::Report;
use chrono::Utc;
use std::collections::HashMap;

#[test]
fn markdown_task_ids_cannot_break_result_rows() {
    let now = Utc::now();
    let report = Report {
        run_id: "run-1".to_string(),
        harness_name: "mock".to_string(),
        benchmark_name: "test".to_string(),
        metrics: RunMetrics::default(),
        results: vec![BenchmarkResult {
            task_id: "task\\one|two\ncontinued".to_string(),
            harness_name: "mock".to_string(),
            benchmark_name: "test".to_string(),
            passed: true,
            score: 1.0,
            response: TaskResponse {
                task_id: "task-1".to_string(),
                output: String::new(),
                patch: None,
                tool_calls: vec![],
                metadata: HashMap::new(),
                latency_ms: 0,
                tokens_input: 0,
                tokens_output: 0,
            },
            validation_output: None,
            error: None,
            started_at: now,
            finished_at: now,
        }],
    };

    let markdown = report.to_markdown();

    assert!(markdown.contains("| task\\\\one\\|two continued |"));
    assert_eq!(
        markdown
            .lines()
            .filter(|line| line.contains("continued"))
            .count(),
        1
    );
}
