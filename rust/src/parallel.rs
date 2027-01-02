//! Process-parallel builds (ADR-425).
//!
//! Cairn compiles one file per process, and the cache already makes each build
//! independent: its key covers the source, target and flags, and its entry is
//! written atomically. So parallelism is a scheduling problem, not a compiler
//! one. This module runs one child of the running executable per source, at
//! most `workers` at a time, and reports each result. Nothing is shared: the
//! children only meet in the cache directory, and each entry there belongs to
//! exactly one key, so the order jobs finish in cannot change the bytes.

use std::path::Path;
use std::process::{Command, Stdio};

/// One source and the image it builds.
pub struct Job {
    pub source: String,
    pub output: String,
}

/// What one job produced.
pub struct Outcome {
    pub output: String,
    pub cached: bool,
    pub ok: bool,
    pub message: String,
}

fn command_for(executable: &Path, job: &Job, cache: Option<&Path>, target: &str, optimise: bool, debug_info: bool, check_heap: bool) -> Command {
    let mut command = Command::new(executable);
    command
        .arg("build")
        .arg(&job.source)
        .arg("-o")
        .arg(&job.output)
        .arg("--json")
        .arg("--target")
        .arg(target);
    if !optimise {
        command.arg("--no-optimize");
    }
    if debug_info {
        command.arg("--debug-info");
    }
    if check_heap {
        command.arg("--check-heap");
    }
    if let Some(dir) = cache {
        command.arg("--cache").arg(dir);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

/// Build every job with at most `workers` children at a time. Outcomes are
/// returned in job order, whatever order the children finish in.
pub fn run(
    executable: &Path,
    jobs: &[Job],
    cache: Option<&Path>,
    target: &str,
    optimise: bool,
    workers: usize,
    debug_info: bool,
    check_heap: bool,
) -> Vec<Outcome> {
    let limit = workers.max(1);
    let mut outcomes: Vec<Option<Outcome>> = (0..jobs.len()).map(|_| None).collect();
    let mut running: Vec<(usize, std::process::Child)> = Vec::new();
    let mut next = 0usize;

    while next < jobs.len() || !running.is_empty() {
        while next < jobs.len() && running.len() < limit {
            let job = &jobs[next];
            match command_for(executable, job, cache, target, optimise, debug_info, check_heap).spawn() {
                Ok(child) => running.push((next, child)),
                Err(error) => {
                    outcomes[next] = Some(Outcome {
                        output: job.output.clone(),
                        cached: false,
                        ok: false,
                        message: format!("cannot start a build: {}", error),
                    });
                }
            }
            next += 1;
        }
        if running.is_empty() {
            break;
        }
        let (index, child) = running.remove(0);
        match child.wait_with_output() {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                let error = String::from_utf8_lossy(&output.stderr).into_owned();
                outcomes[index] = Some(Outcome {
                    output: jobs[index].output.clone(),
                    cached: text.contains("\"cached\": true"),
                    ok: output.status.success(),
                    message: if output.status.success() { String::new() } else { error },
                });
            }
            Err(error) => {
                outcomes[index] = Some(Outcome {
                    output: jobs[index].output.clone(),
                    cached: false,
                    ok: false,
                    message: format!("build failed: {}", error),
                });
            }
        }
    }

    outcomes
        .into_iter()
        .map(|outcome| outcome.unwrap_or_else(|| Outcome {
            output: String::new(),
            cached: false,
            ok: false,
            message: "job was never started".to_string(),
        }))
        .collect()
}