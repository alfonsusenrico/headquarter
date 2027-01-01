//! What the tests of several crates share.

use std::path::Path;
use std::process::Command;

/// Writes a program for a test to run, replacing the one that is there.
///
/// A child process writes it. Were it open for writing in this process, a program that
/// another test starts at that moment would hold a copy of the open file for a while, and
/// Linux runs no program that is open for writing ("Text file busy").
pub fn write_program(path: &Path, contents: &str) {
    let status = Command::new("/bin/sh")
        .args([
            "-c",
            r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#,
            "write_program",
        ])
        .arg(path)
        .arg(contents)
        .status()
        .expect("/bin/sh starts");
    assert!(status.success(), "{} was not written", path.display());
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_program_runs_while_other_programs_start() {
        let path = std::env::temp_dir().join(format!("hq-program-{}", std::process::id()));
        let finished = AtomicBool::new(false);
        let failures: Vec<String> = std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    while !finished.load(Ordering::Relaxed) {
                        // A `PATH` of its own makes Rust fork, which holds open files for
                        // longer than its usual, quicker start.
                        let mut other = Command::new("true");
                        other.env("PATH", "/usr/bin:/bin").status().unwrap();
                    }
                });
            }
            let failures = (0..100)
                .filter_map(|run| {
                    write_program(&path, &format!("#!/bin/sh\nprintf '%s' 'run {run} 100%'\n"));
                    match Command::new(&path).output() {
                        Ok(output) if output.stdout == format!("run {run} 100%").as_bytes() => None,
                        other => Some(format!("run {run}: {other:?}")),
                    }
                })
                .collect();
            finished.store(true, Ordering::Relaxed);
            failures
        });
        let _ = std::fs::remove_file(&path);
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
