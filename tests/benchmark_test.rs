use agentbench::benchmark::swe_bench::SWEBenchSuite;
use agentbench::benchmark::{BenchmarkRegistry, BenchmarkSuite};
use agentbench::config::DatasetConfig;
use std::path::PathBuf;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[tokio::test]
async fn test_swe_bench_load_tasks() {
    let mut suite = SWEBenchSuite::new();
    let config = DatasetConfig {
        source: "local".to_string(),
        path: project_root()
            .join("data/swe-bench-sample.json")
            .to_string_lossy()
            .to_string(),
        split: None,
        subset: None,
        filter: None,
    };

    let result = suite.load_tasks(&config).await;
    assert!(result.is_ok(), "Failed to load tasks: {:?}", result.err());
    assert_eq!(suite.task_count(), 5);

    let tasks = suite.tasks();
    assert_eq!(tasks[0].id, "swe-bench-sample-1");
    assert_eq!(tasks[0].repo, Some("psf/requests".to_string()));
}

#[test]
fn test_benchmark_registry() {
    let mut registry = BenchmarkRegistry::new();
    assert!(registry.list().is_empty());

    let suite = SWEBenchSuite::new();
    registry.register("swe_bench".to_string(), Box::new(suite));

    let list = registry.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0], "swe_bench");

    let retrieved = registry.get("swe_bench");
    assert!(retrieved.is_some());
    assert_eq!(retrieved.unwrap().name(), "swe_bench");
}

mod swe_bench_grading {
    use agentbench::benchmark::swe_bench::SWEBenchSuite;
    use agentbench::benchmark::{BenchmarkSuite, BenchmarkTask, UNGRADED_PREFIX};
    use agentbench::harness::TaskResponse;
    use agentbench::metrics::RunMetrics;
    use std::collections::HashMap;

    fn task() -> BenchmarkTask {
        BenchmarkTask {
            id: "t1".into(),
            task_type: "swe_bench".into(),
            repo: None,
            base_commit: None,
            problem_statement: String::new(),
            hints: vec![],
            test_patch: None,
            expected_files: vec![],
            metadata: HashMap::new(),
        }
    }

    fn response(patch: Option<&str>) -> TaskResponse {
        TaskResponse {
            task_id: "t1".into(),
            output: String::new(),
            patch: patch.map(|p| p.to_string()),
            tool_calls: vec![],
            metadata: HashMap::new(),
            latency_ms: 1,
            tokens_input: 0,
            tokens_output: 0,
        }
    }

    #[tokio::test]
    async fn diff_looking_patch_is_never_a_pass() {
        let suite = SWEBenchSuite::new();
        let r = suite
            .validate(
                &task(),
                &response(Some("diff --git a/x b/x\n--- a/x\n+++ b/x\n")),
            )
            .await
            .unwrap();
        assert!(!r.passed);
        assert_eq!(r.score, 0.0);
        assert!(r.is_ungraded());
        assert!(r.error.unwrap().starts_with(UNGRADED_PREFIX));
    }

    #[tokio::test]
    async fn missing_patch_is_a_graded_failure() {
        let suite = SWEBenchSuite::new();
        let r = suite.validate(&task(), &response(None)).await.unwrap();
        assert!(!r.passed);
        assert!(!r.is_ungraded());
    }

    #[tokio::test]
    async fn ungraded_results_are_left_out_of_the_pass_rate() {
        let suite = SWEBenchSuite::new();
        let ungraded = suite
            .validate(&task(), &response(Some("--- a/x\n+++ b/x\n")))
            .await
            .unwrap();
        let failed = suite.validate(&task(), &response(None)).await.unwrap();
        let results = vec![ungraded.clone(), failed];
        let m = RunMetrics::from_results(&results);
        assert_eq!(m.total_tasks, 2);
        assert_eq!(m.ungraded_tasks, 1);
        assert_eq!(m.passed_tasks, 0);
        assert_eq!(m.failed_tasks, 1);
        assert_eq!(m.pass_rate, 0.0);
        // all ungraded: no rate at all, rather than a made-up one
        assert_eq!(suite.aggregate_score(&[ungraded]), 0.0);
    }

    #[tokio::test]
    async fn ungraded_passes_do_not_inflate_the_aggregate_score() {
        let suite = SWEBenchSuite::new();
        let mut ungraded_pass = suite
            .validate(&task(), &response(Some("--- a/x\n+++ b/x\n")))
            .await
            .unwrap();
        ungraded_pass.passed = true;
        ungraded_pass.score = 1.0;
        let graded_failure = suite.validate(&task(), &response(None)).await.unwrap();

        assert_eq!(suite.aggregate_score(&[ungraded_pass, graded_failure]), 0.0);
    }

    #[tokio::test]
    async fn ungraded_passes_are_excluded_from_run_outcome_counts() {
        let suite = SWEBenchSuite::new();
        let mut ungraded = suite
            .validate(&task(), &response(Some("--- a/x\n+++ b/x\n")))
            .await
            .unwrap();
        ungraded.passed = true;
        ungraded.score = 1.0;

        let metrics = RunMetrics::from_results(&[ungraded]);

        assert_eq!(metrics.total_tasks, 1);
        assert_eq!(metrics.passed_tasks, 0);
        assert_eq!(metrics.failed_tasks, 0);
        assert_eq!(metrics.ungraded_tasks, 1);
        assert_eq!(metrics.pass_rate, 0.0);
    }
}
