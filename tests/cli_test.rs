use agentbench::cli::{Cli, Commands, OutputFormat};
use clap::{error::ErrorKind, Parser};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn run_output_accepts_only_supported_formats() {
    for (value, expected) in [
        ("table", OutputFormat::Table),
        ("json", OutputFormat::Json),
        ("markdown", OutputFormat::Markdown),
    ] {
        let cli = Cli::try_parse_from([
            "agentbench",
            "run",
            "--config",
            "bench.yml",
            "--output",
            value,
        ])
        .unwrap();
        let Commands::Run { output, .. } = cli.command else {
            panic!("expected run command");
        };
        assert_eq!(output, expected);
    }

    let error = Cli::try_parse_from([
        "agentbench",
        "run",
        "--config",
        "bench.yml",
        "--output",
        "josn",
    ])
    .err()
    .unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn run_max_tasks_must_be_positive() {
    let cli = Cli::try_parse_from([
        "agentbench",
        "run",
        "--config",
        "bench.yml",
        "--max-tasks",
        "1",
    ])
    .unwrap();
    let Commands::Run { max_tasks, .. } = cli.command else {
        panic!("expected run command");
    };
    assert_eq!(max_tasks, NonZeroUsize::new(1));

    let error = Cli::try_parse_from([
        "agentbench",
        "run",
        "--config",
        "bench.yml",
        "--max-tasks",
        "0",
    ])
    .err()
    .unwrap();
    assert_eq!(error.kind(), ErrorKind::ValueValidation);
}

#[test]
fn dry_run_rejects_unknown_harness_before_creating_a_run() {
    let dir = tempfile::tempdir().unwrap();
    let dataset = project_root().join("data/swe-bench-sample.json");
    let config = std::fs::read_to_string(project_root().join("benches/sample-benchmark.yml"))
        .unwrap()
        .replace(
            "path: \"./data/swe-bench-sample.json\"",
            &format!("path: \"{}\"", dataset.display()),
        );
    let config_path = dir.path().join("benchmark.yml");
    std::fs::write(&config_path, config).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentbench"))
        .current_dir(dir.path())
        .arg("run")
        .arg("--config")
        .arg(&config_path)
        .arg("--dry-run")
        .arg("--harness")
        .arg("definitely-not-a-harness")
        .arg("--max-tasks")
        .arg("1")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unknown harness"));
    assert!(!dir.path().join("agentbench.db").exists());
}
