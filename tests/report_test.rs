use agentbench::benchmark::{BenchmarkResult, UNGRADED_PREFIX};
use agentbench::harness::TaskResponse;
use agentbench::metrics::RunMetrics;
use agentbench::report::Report;
use chrono::{DateTime, Utc};
use std::collections::HashMap;

#[test]
fn markdown_task_ids_cannot_break_result_rows() {
    let now = DateTime::<Utc>::from_timestamp(0, 0).unwrap();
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

fn result(task_id: &str, passed: bool, error: Option<String>) -> BenchmarkResult {
    BenchmarkResult {
        task_id: task_id.to_string(),
        harness_name: "mock".to_string(),
        benchmark_name: "test".to_string(),
        passed,
        score: if passed { 1.0 } else { 0.0 },
        response: TaskResponse {
            task_id: task_id.to_string(),
            output: format!("output for {task_id}"),
            patch: passed.then(|| "diff --git a/file b/file".to_string()),
            tool_calls: vec![],
            metadata: HashMap::from([("model".to_string(), "gpt-4o".to_string())]),
            latency_ms: 25,
            tokens_input: 100,
            tokens_output: 50,
        },
        validation_output: Some("validator output".to_string()),
        error,
        started_at: DateTime::<Utc>::from_timestamp(10, 0).unwrap(),
        finished_at: DateTime::<Utc>::from_timestamp(20, 0).unwrap(),
    }
}

fn report(results: Vec<BenchmarkResult>) -> Report {
    let metrics = RunMetrics::from_results(&results);
    Report {
        run_id: "run-1".to_string(),
        harness_name: "mock".to_string(),
        benchmark_name: "test".to_string(),
        metrics,
        results,
    }
}

#[test]
fn html_escapes_metadata_and_distinguishes_all_result_statuses() {
    let mut report = report(vec![
        result("pass", true, None),
        result("fail", false, None),
        result(
            "ungraded",
            false,
            Some(format!("{UNGRADED_PREFIX} no validator")),
        ),
        result("<task>&\"", true, None),
    ]);
    report.harness_name = "mock\"><script>".to_string();
    report.benchmark_name = "a&b".to_string();

    let html = report.to_html();

    assert!(html.contains("Harness: mock&quot;&gt;&lt;script&gt;"));
    assert!(html.contains("Benchmark: a&amp;b"));
    assert!(html.contains("<td>&lt;task&gt;&amp;&quot;</td>"));
    assert!(!html.contains("Harness: mock\"><script>"));
    assert!(html.contains("<tr class=\"pass\"><td>pass</td><td>PASS</td>"));
    assert!(html.contains("<tr class=\"fail\"><td>fail</td><td>FAIL</td>"));
    assert!(html.contains("<tr class=\"ungraded\"><td>ungraded</td><td>UNGRADED</td>"));
}

#[test]
fn json_output_round_trips_results_and_computed_metrics() {
    let report = report(vec![
        result("passed", true, None),
        result(
            "ungraded",
            false,
            Some(format!("{UNGRADED_PREFIX} unavailable")),
        ),
    ]);

    let value: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    assert_eq!(value["run_id"], "run-1");
    assert_eq!(value["metrics"]["total_tasks"], 2);
    assert_eq!(value["metrics"]["passed_tasks"], 1);
    assert_eq!(value["metrics"]["failed_tasks"], 0);
    assert_eq!(value["metrics"]["ungraded_tasks"], 1);
    assert_eq!(value["metrics"]["pass_rate"], 1.0);

    let decoded_results: Vec<BenchmarkResult> =
        serde_json::from_value(value["results"].clone()).unwrap();
    assert_eq!(decoded_results.len(), 2);
    assert_eq!(decoded_results[0].task_id, "passed");
    assert_eq!(decoded_results[0].response.output, "output for passed");
    assert_eq!(
        decoded_results[0].response.patch.as_deref(),
        Some("diff --git a/file b/file")
    );
    assert_eq!(decoded_results[0].response.tokens_input, 100);
    assert_eq!(
        decoded_results[0].started_at,
        DateTime::<Utc>::from_timestamp(10, 0).unwrap()
    );
    assert!(decoded_results[1].is_ungraded());

    let decoded_metrics: RunMetrics = serde_json::from_value(value["metrics"].clone()).unwrap();
    assert_eq!(decoded_metrics.total_tasks, 2);
    assert_eq!(decoded_metrics.ungraded_tasks, 1);
    assert_eq!(decoded_metrics.total_latency_ms, 50);
}
