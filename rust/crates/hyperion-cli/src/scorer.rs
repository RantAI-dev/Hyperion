//! The `script` code scorer: runs a user command with the trial JSON on stdin and reads the
//! answer on stdout. A local process by design, so it runs only under `hyperion eval run` and
//! only on Unix; the server never sees it.
use std::path::PathBuf;
use std::process::Stdio;

use hyperion_core::AssertionKind;
use hyperion_providers::{
    CodeRequest, CodeScorer, CodeVerdict, MAX_SCORER_ANSWER_BYTES, parse_scorer_answer,
    scorer_payload,
};
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A `script` scorer running in the suite file's directory, with the user's environment.
pub struct ScriptScorer {
    cwd: PathBuf,
}

impl ScriptScorer {
    #[must_use]
    pub fn new(cwd: PathBuf) -> Self {
        Self { cwd }
    }
}

#[async_trait::async_trait]
impl CodeScorer for ScriptScorer {
    fn supports(&self, kind: &AssertionKind) -> bool {
        matches!(kind, AssertionKind::Script { .. })
    }

    async fn score(&self, req: &CodeRequest) -> Result<CodeVerdict, String> {
        #[cfg(not(unix))]
        {
            let _ = (self, req);
            return Err("script scorers are supported only on Unix".to_owned());
        }
        #[cfg(unix)]
        {
            self.score_unix(req).await
        }
    }
}

#[cfg(unix)]
impl ScriptScorer {
    async fn score_unix(&self, req: &CodeRequest) -> Result<CodeVerdict, String> {
        let AssertionKind::Script {
            command,
            timeout_ms: _,
        } = &req.assertion.kind
        else {
            return Err("The scorer does not handle this assertion kind.".to_owned());
        };
        let Some((program, args)) = command.split_first() else {
            return Err("The scorer command is empty.".to_owned());
        };
        let payload = serde_json::to_vec(&scorer_payload(req))
            .map_err(|_| "The scorer request could not be encoded.".to_owned())?;
        let mut child = tokio::process::Command::new(program)
            .args(args)
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| format!("The scorer could not be started: {error}."))?;
        let timeout = std::time::Duration::from_millis(req.assertion.effective_timeout_ms());
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let answer_limit = u64::try_from(MAX_SCORER_ANSWER_BYTES).unwrap_or(u64::MAX);
        let operation = async {
            // A scorer that exits early closes its stdin; that write error is superseded by the
            // non-zero exit the status check reports below, so it is ignored. Dropping stdin
            // after the write is what lets a scorer that reads to EOF finish.
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(&payload).await;
            }
            let read_stdout = async {
                let mut buffer = Vec::new();
                if let Some(reader) = stdout {
                    let _ = reader
                        .take(answer_limit.saturating_add(1))
                        .read_to_end(&mut buffer)
                        .await;
                }
                Ok::<_, ()>(buffer)
            };
            let read_stderr = async {
                let buffer = match stderr {
                    Some(reader) => drain_keeping(reader, STDERR_KEEP_BYTES).await,
                    None => Vec::new(),
                };
                Ok::<_, ()>(buffer)
            };
            let (stdout_buffer, stderr_buffer) =
                tokio::try_join!(read_stdout, read_stderr).unwrap_or_default();
            let status = child.wait().await;
            (status, stdout_buffer, stderr_buffer)
        };
        let (status, stdout_buffer, stderr_buffer) =
            match tokio::time::timeout(timeout, operation).await {
                Ok(done) => done,
                Err(_) => {
                    kill_scorer(&mut child).await;
                    return Err("The scorer did not answer before the timeout.".to_owned());
                }
            };
        // An answer over the cap fails on the cap, not on how the child died closing its stdout.
        if stdout_buffer.len() > MAX_SCORER_ANSWER_BYTES {
            kill_scorer(&mut child).await;
            return Err("The scorer answer is over 64 KiB.".to_owned());
        }
        let status = status.map_err(|_| "The scorer could not be read.".to_owned())?;
        if !status.success() {
            let excerpt = String::from_utf8_lossy(
                stderr_buffer
                    .get(..stderr_buffer.len().min(2048))
                    .unwrap_or_default(),
            )
            .into_owned();
            // The report reason carries the first 2 KiB; the log carries at least that much too.
            tracing::warn!(status = %status, stderr = %excerpt, "script scorer failed");
            let status_text = match status.code() {
                Some(code) => format!("exit code {code}"),
                None => format!("{status}"),
            };
            return Err(if excerpt.is_empty() {
                format!("The scorer exited with {status_text}.")
            } else {
                format!("The scorer exited with {status_text}. {excerpt}")
            });
        }
        parse_scorer_answer(&stdout_buffer)
    }
}

/// How much of a scorer's stderr is kept for the log and the failure reason.
const STDERR_KEEP_BYTES: usize = 64 * 1024;

/// Reads `reader` to its end and keeps the first `keep` bytes. The rest is read and dropped, so a
/// chatty scorer never blocks on a full pipe or dies of a broken one before its answer is read.
async fn drain_keeping(mut reader: impl tokio::io::AsyncRead + Unpin, keep: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8 * 1024];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let room = keep.saturating_sub(kept.len());
                kept.extend_from_slice(chunk.get(..read.min(room)).unwrap_or_default());
            }
        }
    }
    kept
}

/// Kills the scorer's whole process group, then waits, so a timed-out scorer's children do not
/// outlive it and the spawned trait never blocks on a dead child.
///
/// The child leads its own process group by construction (`process_group(0)` makes its group id
/// equal to its pid), so `kill -s KILL -- -<pid>` reaches the leader and its grandchildren. The
/// `--` matters on procps-ng `kill`, which otherwise reads `-<pid>` as an option and kills
/// nothing while still exiting 0. When the group signal reports failure (an exotic `kill`, or
/// nothing on the same group), each member found through /proc is signalled as a Linux fallback;
/// away from Linux the fallback is empty and the group signal alone runs.
#[cfg(unix)]
async fn kill_scorer(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        let group = std::process::Command::new("kill")
            .arg("-s")
            .arg("KILL")
            .arg("--")
            .arg(format!("-{pid}"))
            .status();
        let delivered = group.map(|status| status.success()).unwrap_or(false);
        if !delivered && process_group_of(pid) == Some(pid) {
            for _ in 0..2 {
                for member in group_members(pid) {
                    let _ = std::process::Command::new("kill")
                        .arg("-9")
                        .arg(member.to_string())
                        .status();
                }
            }
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

/// A process's group through its /proc entry; `None` when Linux cannot say.
#[cfg(unix)]
fn process_group_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit(')').next()?;
    let mut fields = rest.split_whitespace();
    fields.next()?;
    fields.next()?;
    fields.next()?.parse().ok()
}

/// Every pid in one process group, from /proc. Empty away from Linux.
#[cfg(unix)]
fn group_members(pgid: u32) -> Vec<u32> {
    let mut members = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return members;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if process_group_of(pid) == Some(pgid) {
            members.push(pid);
        }
    }
    members
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::*;
    use hyperion_core::{Assertion, TargetOutput};
    use std::collections::BTreeMap;

    /// True when nothing runs under `pid`: either the /proc entry is gone or it is a zombie
    /// waiting to be reaped.
    fn process_dead(pid: u32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return true;
        };
        stat.rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .is_some_and(|state| state == "Z" || state == "X")
    }

    /// Writes `body` as `score.py` in a fresh directory and returns it with the scorer request.
    fn request_with_script(
        body: &str,
        timeout_ms: Option<u64>,
    ) -> (tempfile::TempDir, CodeRequest) {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("score.py");
        std::fs::write(&script, body).unwrap();
        let request = CodeRequest {
            assertion: Assertion {
                kind: AssertionKind::Script {
                    command: vec!["python3".to_owned(), script.to_string_lossy().into_owned()],
                    timeout_ms,
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            case_key: "greet".to_owned(),
            input: serde_json::json!("hi"),
            output: TargetOutput {
                text: "hello".to_owned(),
                ..TargetOutput::default()
            },
            expected: None,
            context: Vec::new(),
            metadata: serde_json::json!({"tags": []}),
            vars: BTreeMap::new(),
        };
        (dir, request)
    }

    #[tokio::test]
    async fn a_script_scorer_scores_from_stdout() {
        let (dir, request) = request_with_script(
            "import json, sys\n\
             req = json.load(sys.stdin)\n\
             assert req[\"caseKey\"] == \"greet\"\n\
             print(json.dumps({\"score\": 0.8, \"reason\": \"looks good\"}))\n",
            None,
        );
        let verdict = ScriptScorer::new(dir.path().to_path_buf())
            .score(&request)
            .await
            .unwrap();
        assert!((verdict.value - 0.8).abs() < 1e-9);
        assert_eq!(verdict.reason.as_deref(), Some("looks good"));
    }

    #[tokio::test]
    async fn a_failing_script_reports_its_stderr() {
        let (dir, request) = request_with_script(
            "import sys\nsys.stderr.write('nope: nothing to say')\nsys.exit(3)\n",
            None,
        );
        let error = ScriptScorer::new(dir.path().to_path_buf())
            .score(&request)
            .await
            .unwrap_err();
        assert!(error.contains("exit code 3"), "{error}");
        assert!(error.contains("nope: nothing to say"), "{error}");
    }

    #[tokio::test]
    async fn an_oversized_stdout_fails_on_the_cap_not_the_traceback() {
        // 1 MiB on stdout: the read caps at 64 KiB, the group dies, and the reason names the cap
        // instead of the BrokenPipe that closing the pipe would otherwise cause.
        let (dir, request) = request_with_script(
            "import sys\nsys.stdout.write('x' * (1024 * 1024))\nsys.stdout.flush()\n",
            None,
        );
        let error = ScriptScorer::new(dir.path().to_path_buf())
            .score(&request)
            .await
            .unwrap_err();
        assert!(error.contains("over 64 KiB"), "{error}");
        assert!(!error.contains("BrokenPipe"), "{error}");
        assert!(!error.contains("Traceback"), "{error}");
    }

    #[tokio::test]
    async fn the_drain_keeps_exactly_the_first_bytes_and_reads_the_rest() {
        let text: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let kept = drain_keeping(text.as_slice(), STDERR_KEEP_BYTES).await;
        assert_eq!(kept.len(), STDERR_KEEP_BYTES);
        assert_eq!(kept.as_slice(), &text[..STDERR_KEEP_BYTES]);
        let short = drain_keeping(&b"short"[..], STDERR_KEEP_BYTES).await;
        assert_eq!(short, b"short");
    }

    #[tokio::test]
    async fn a_chatty_stderr_is_drained_and_the_answer_still_scores() {
        // 1 MiB on stderr must not block the child: it is drained, and the real answer scores.
        let (dir, request) = request_with_script(
            "import json, sys\n\
             sys.stderr.write('x' * (1024 * 1024))\n\
             sys.stderr.flush()\n\
             print(json.dumps({\"score\": 0.7}))\n",
            None,
        );
        let verdict = ScriptScorer::new(dir.path().to_path_buf())
            .score(&request)
            .await
            .unwrap();
        assert!((verdict.value - 0.7).abs() < 1e-9);
    }

    #[tokio::test]
    async fn a_slow_script_times_out_and_its_group_dies() {
        let (dir, request) = request_with_script(
            "import subprocess, sys, time\n\
             child = subprocess.Popen(['sleep', '60'])\n\
             with open('child.pid', 'w') as handle:\n\
             \x20   handle.write(str(child.pid))\n\
             time.sleep(60)\n",
            Some(1000),
        );
        let cwd = dir.path().to_path_buf();
        let error = ScriptScorer::new(cwd.clone())
            .score(&request)
            .await
            .unwrap_err();
        assert!(error.contains("timeout"), "{error}");
        let pid_text = std::fs::read_to_string(cwd.join("child.pid")).unwrap();
        let pid = pid_text.trim().parse::<u32>().unwrap();
        // Give the kill a moment, then assert the grandchild is gone; clean up if it survived.
        for _ in 0..20 {
            if process_dead(pid) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let _ = std::process::Command::new("kill")
            .arg("-9")
            .arg(pid.to_string())
            .status();
        panic!("the scorer's child {pid} survived the group kill");
    }
}
