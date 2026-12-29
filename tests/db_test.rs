use agentbench::benchmark::BenchmarkResult;
use agentbench::db::Database;
use agentbench::error::BenchError;
use agentbench::harness::TaskResponse;
use chrono::{DateTime, Utc};
use std::collections::HashMap;

fn timestamp(seconds: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(seconds, 0).unwrap()
}

fn result(task_id: &str, patch: Option<&str>, error: Option<&str>) -> BenchmarkResult {
    BenchmarkResult {
        task_id: task_id.to_string(),
        harness_name: "mock".to_string(),
        benchmark_name: "test".to_string(),
        passed: patch.is_some(),
        score: if patch.is_some() { 1.0 } else { 0.25 },
        response: TaskResponse {
            task_id: task_id.to_string(),
            output: format!("output for {task_id}"),
            patch: patch.map(str::to_string),
            tool_calls: vec![],
            metadata: HashMap::new(),
            latency_ms: 123,
            tokens_input: 45,
            tokens_output: 67,
        },
        validation_output: None,
        error: error.map(str::to_string),
        started_at: timestamp(10),
        finished_at: timestamp(20),
    }
}

#[test]
fn run_lifecycle_round_trips_results_and_summary() {
    let db = Database::open_in_memory().unwrap();
    let started = timestamp(100);
    db.create_run("run-1", "mock", "swe_bench", started)
        .unwrap();

    let running = db.get_run("run-1").unwrap().unwrap();
    assert_eq!(running.id, "run-1");
    assert_eq!(running.harness_name, "mock");
    assert_eq!(running.benchmark_name, "swe_bench");
    assert_eq!(running.started_at, started.to_rfc3339());
    assert_eq!(running.status, "running");
    assert_eq!(running.finished_at, None);
    assert_eq!(running.aggregate_score, None);
    assert_eq!(running.tasks_completed, None);

    db.save_result("run-1", &result("task-z", Some("diff --git a/z b/z"), None))
        .unwrap();
    db.save_result("run-1", &result("task-a", None, Some("validation failed")))
        .unwrap();

    let results = db.get_results("run-1").unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].task_id, "task-a");
    assert_eq!(results[1].task_id, "task-z");
    assert!(!results[0].passed);
    assert_eq!(results[0].score, 0.25);
    assert_eq!(results[0].latency_ms, Some(123));
    assert_eq!(results[0].tokens_input, Some(45));
    assert_eq!(results[0].tokens_output, Some(67));
    assert_eq!(results[0].output.as_deref(), Some("output for task-a"));
    assert_eq!(results[0].patch, None);
    assert_eq!(results[0].error.as_deref(), Some("validation failed"));
    assert_eq!(
        results[0].started_at.as_deref(),
        Some(timestamp(10).to_rfc3339().as_str())
    );
    assert_eq!(
        results[0].finished_at.as_deref(),
        Some(timestamp(20).to_rfc3339().as_str())
    );
    assert!(results[1].passed);
    assert_eq!(results[1].patch.as_deref(), Some("diff --git a/z b/z"));
    assert_eq!(results[1].error, None);

    let finished = timestamp(200);
    db.finish_run("run-1", finished, 0.5, 2).unwrap();
    let completed = db.get_run("run-1").unwrap().unwrap();
    assert_eq!(completed.status, "completed");
    assert_eq!(
        completed.finished_at.as_deref(),
        Some(finished.to_rfc3339().as_str())
    );
    assert_eq!(completed.aggregate_score, Some(0.5));
    assert_eq!(completed.tasks_completed, Some(2));
}

#[test]
fn run_list_is_newest_first_and_honors_limit() {
    let db = Database::open_in_memory().unwrap();
    db.create_run("oldest", "mock", "test", timestamp(100))
        .unwrap();
    db.create_run("newest", "mock", "test", timestamp(300))
        .unwrap();
    db.create_run("middle", "mock", "test", timestamp(200))
        .unwrap();

    let runs = db.get_runs(2).unwrap();
    assert_eq!(
        runs.iter().map(|run| run.id.as_str()).collect::<Vec<_>>(),
        vec!["newest", "middle"]
    );
    assert!(db.get_runs(0).unwrap().is_empty());
    assert!(db.get_run("missing").unwrap().is_none());
    assert!(db.get_results("missing").unwrap().is_empty());
}

#[test]
fn file_database_preserves_results_across_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("agentbench.db");
    let path = path.to_str().unwrap();

    {
        let db = Database::new(path).unwrap();
        db.create_run("persistent", "codex", "terminal_bench", timestamp(100))
            .unwrap();
        db.save_result("persistent", &result("task-1", Some("patch"), None))
            .unwrap();
        db.finish_run("persistent", timestamp(200), 1.0, 1).unwrap();
        db.init_schema().unwrap();
    }

    let reopened = Database::new(path).unwrap();
    let run = reopened.get_run("persistent").unwrap().unwrap();
    assert_eq!(run.status, "completed");
    assert_eq!(run.aggregate_score, Some(1.0));
    let results = reopened.get_results("persistent").unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].task_id, "task-1");
    assert_eq!(results[0].patch.as_deref(), Some("patch"));
}

#[test]
fn duplicate_runs_and_orphaned_results_are_rejected() {
    let db = Database::open_in_memory().unwrap();
    db.create_run("run-1", "mock", "test", timestamp(100))
        .unwrap();

    let duplicate = db
        .create_run("run-1", "other", "other", timestamp(200))
        .unwrap_err();
    assert!(matches!(duplicate, BenchError::Database(_)));
    assert!(duplicate.to_string().contains("UNIQUE constraint failed"));

    let orphaned = db
        .save_result("missing", &result("task-1", None, None))
        .unwrap_err();
    assert!(matches!(orphaned, BenchError::Database(_)));
    assert!(orphaned
        .to_string()
        .contains("FOREIGN KEY constraint failed"));
}
