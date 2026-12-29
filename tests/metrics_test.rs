use agentbench::benchmark::BenchmarkResult;
use agentbench::harness::TaskResponse;
use agentbench::metrics::{BudgetTracker, RunMetrics};
use chrono::{DateTime, Utc};
use std::collections::HashMap;

fn result(
    task_id: &str,
    model: &str,
    passed: bool,
    latency_ms: u64,
    tokens_input: u64,
    tokens_output: u64,
) -> BenchmarkResult {
    let timestamp = DateTime::<Utc>::from_timestamp(0, 0).unwrap();
    BenchmarkResult {
        task_id: task_id.to_string(),
        harness_name: "mock".to_string(),
        benchmark_name: "test".to_string(),
        passed,
        score: if passed { 1.0 } else { 0.0 },
        response: TaskResponse {
            task_id: task_id.to_string(),
            output: String::new(),
            patch: None,
            tool_calls: vec![],
            metadata: HashMap::from([("model".to_string(), model.to_string())]),
            latency_ms,
            tokens_input,
            tokens_output,
        },
        validation_output: None,
        error: None,
        started_at: timestamp,
        finished_at: timestamp,
    }
}

#[test]
fn run_metrics_combines_usage_and_model_specific_costs() {
    let metrics = RunMetrics::from_results(&[
        result("passed", "gpt-4o", true, 100, 1_000, 500),
        result("failed", "gpt-4o-mini", false, 300, 2_000, 1_000),
    ]);

    assert_eq!(metrics.total_tasks, 2);
    assert_eq!(metrics.passed_tasks, 1);
    assert_eq!(metrics.failed_tasks, 1);
    assert_eq!(metrics.total_latency_ms, 400);
    assert_eq!(metrics.avg_latency_ms, 200.0);
    assert_eq!(metrics.total_tokens_input, 3_000);
    assert_eq!(metrics.total_tokens_output, 1_500);
    assert_eq!(metrics.pass_rate, 0.5);
    assert!((metrics.total_cost_usd - 0.0084).abs() < 1e-12);
}

#[test]
fn run_metrics_empty_input_has_zero_rates_and_averages() {
    let metrics = RunMetrics::from_results(&[]);

    assert_eq!(metrics.total_tasks, 0);
    assert_eq!(metrics.pass_rate, 0.0);
    assert_eq!(metrics.avg_latency_ms, 0.0);
    assert!(metrics.pass_rate.is_finite());
    assert!(metrics.avg_latency_ms.is_finite());
}

#[test]
fn budget_alerts_use_warning_and_exceeded_boundaries() {
    let mut below_warning = RunMetrics {
        total_cost_usd: 79.99,
        ..RunMetrics::default()
    };
    assert_eq!(below_warning.check_budget(100.0), None);

    below_warning.total_cost_usd = 80.0;
    assert_eq!(
        below_warning.check_budget(100.0).as_deref(),
        Some("BUDGET WARNING: $80.0000 spent of $100.0000 budget (80.0%)")
    );

    below_warning.total_cost_usd = 100.0;
    assert_eq!(
        below_warning.check_budget(100.0).as_deref(),
        Some("BUDGET ALERT: $100.0000 spent of $100.0000 budget (100.0%)")
    );
}

#[test]
fn budget_tracker_records_each_crossed_threshold_and_clamps_remaining() {
    let mut tracker = BudgetTracker::new(100.0);

    tracker.add_cost(74.0);
    assert!(tracker.alerts.is_empty());
    assert_eq!(tracker.remaining(), 26.0);

    tracker.add_cost(1.0);
    tracker.add_cost(15.0);
    tracker.add_cost(10.0);

    assert_eq!(
        tracker.alerts,
        vec![
            "BUDGET WARNING: $75.0000 / $100.0000 (75.0%)",
            "BUDGET CRITICAL: $90.0000 / $100.0000 (90.0%)",
            "BUDGET EXCEEDED: $100.0000 / $100.0000",
        ]
    );
    assert!(tracker.is_exceeded());
    assert_eq!(tracker.remaining(), 0.0);

    tracker.add_cost(5.0);
    assert_eq!(tracker.remaining(), 0.0);
    assert_eq!(tracker.spent_usd, 105.0);
}
