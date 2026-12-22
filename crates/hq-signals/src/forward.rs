//! Delivery of raw hook payloads from injected hook programs to a listener.
//!
//! The wire format is one JSON object per line:
//! `{"agent": "<id>", "raw": "<payload>", "session": "<host session id>"}`, where
//! `session` comes from the launching host's `HQ_SESSION` environment variable.
//! The payload stays a string so the hook side never has to understand it; the
//! listener normalizes it and drops all text. Payloads exist only in memory and on
//! this local socket.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Upper bound for delivering one payload, and for waiting until it is taken in, keeping hooks far inside the one-second
/// budget even when the listener is stuck.
pub const SEND_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedPayload {
    pub agent: String,
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Snapshot before the short-lived helper exits. Older helpers omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ancestors: Option<Vec<u32>>,
}

/// Sends one payload line. Errors are returned for tests; hook programs ignore them.
pub fn send(socket: &Path, agent: &str, raw: &str, session: Option<&str>) -> std::io::Result<()> {
    write(socket, agent, raw, session).map(drop)
}

/// Sends one payload line and waits until the listener has taken it in, for a payload that
/// must be handled before the agent goes on. The host closes the connection once it has
/// handled every line. A stuck listener costs at most [`SEND_TIMEOUT`] in all.
pub fn deliver(
    socket: &Path,
    agent: &str,
    raw: &str,
    session: Option<&str>,
) -> std::io::Result<()> {
    let started = Instant::now();
    let mut stream = write(socket, agent, raw, session)?;
    stream.shutdown(Shutdown::Write)?;
    let left = SEND_TIMEOUT.saturating_sub(started.elapsed());
    // A zero timeout is an error, not "no wait".
    stream.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
    stream.read(&mut [0]).map(drop)
}

fn write(
    socket: &Path,
    agent: &str,
    raw: &str,
    session: Option<&str>,
) -> std::io::Result<UnixStream> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(SEND_TIMEOUT))?;
    let mut line = serde_json::to_vec(&ForwardedPayload {
        agent: agent.to_owned(),
        raw: raw.to_owned(),
        session: session.map(str::to_owned),
        ancestors: (agent == "claude" && session.is_some()).then(crate::resources::own_ancestors),
    })?;
    line.push(b'\n');
    stream.write_all(&line)?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::os::unix::net::UnixListener;

    fn temp_socket(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("hq-forward-{}-{name}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn missing_listener_fails_fast() {
        let socket = temp_socket("missing");
        let started = std::time::Instant::now();
        assert!(send(&socket, "claude", "{}", None).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn payload_arrives_as_one_line() {
        let socket = temp_socket("present");
        let listener = UnixListener::bind(&socket).unwrap();
        send(&socket, "codex", "{\"a\":\n1}", Some("h1")).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let line = std::io::BufReader::new(stream)
            .lines()
            .next()
            .unwrap()
            .unwrap();
        let payload: ForwardedPayload = serde_json::from_str(&line).unwrap();
        assert_eq!(payload.agent, "codex");
        assert_eq!(payload.raw, "{\"a\":\n1}");
        assert_eq!(payload.session.as_deref(), Some("h1"));
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn delivering_waits_until_the_payload_is_taken_in() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let socket = temp_socket("deliver");
        let listener = UnixListener::bind(&socket).unwrap();
        let handled = Arc::new(AtomicBool::new(false));
        let host = std::thread::spawn({
            let handled = Arc::clone(&handled);
            move || {
                let (stream, _) = listener.accept().unwrap();
                // As the host reads: each line is handled before the next is asked for.
                for line in std::io::BufReader::new(stream).lines() {
                    line.unwrap();
                    std::thread::sleep(Duration::from_millis(100));
                    handled.store(true, Ordering::SeqCst);
                }
            }
        });
        deliver(&socket, "claude", "{}", None).unwrap();
        assert!(handled.load(Ordering::SeqCst), "returned too early");
        host.join().unwrap();
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn a_stuck_listener_does_not_hold_the_agent() {
        let socket = temp_socket("stuck");
        let _listener = UnixListener::bind(&socket).unwrap();
        let started = Instant::now();
        assert!(deliver(&socket, "claude", "{}", None).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_file(&socket);
    }
}
