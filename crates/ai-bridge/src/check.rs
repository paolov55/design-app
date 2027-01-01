//! "Check the connection": runs the app's stdio bridge the way an assistant would and
//! reports whether it gets through to the open editor.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Works,
    /// The bridge program could not be run, or said nothing that makes sense.
    NotStarted,
    /// It could not read the access token from the system's credential store.
    NoToken,
    /// Nothing answered on the port.
    Unreachable,
    /// Something answered and did not accept the token.
    Refused,
}

const ALL: [(Probe, &str); 5] = [
    (Probe::Works, "works"),
    (Probe::NotStarted, "not-started"),
    (Probe::NoToken, "no-token"),
    (Probe::Unreachable, "unreachable"),
    (Probe::Refused, "refused"),
];

impl Probe {
    /// What the bridge prints for it.
    pub(crate) fn word(self) -> &'static str {
        ALL.iter().find(|(p, _)| *p == self).map_or("", |(_, w)| w)
    }

    fn from_word(word: &str) -> Self {
        ALL.iter()
            .find(|(_, w)| *w == word.trim())
            .map_or(Self::NotStarted, |(p, _)| *p)
    }
}

/// Runs `program mcp-stdio --port N --check`. Blocks, for at most `limit`: the computer
/// may stop to ask the person whether the program may read the token.
pub(crate) fn run(program: &Path, port: u16, limit: Duration) -> Probe {
    let mut command = Command::new(program);
    command
        .args(["mcp-stdio", "--port", &port.to_string(), "--check"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // No console window flashing up.
        command.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = command.spawn() else {
        return Probe::NotStarted;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                // Still waiting on the credential store is the only slow part.
                return Probe::NoToken;
            }
        }
    }
    let mut said = String::new();
    if let Some(out) = child.stdout.take() {
        // One word; anything far longer is not the bridge.
        let _ = out.take(64).read_to_string(&mut said);
    }
    Probe::from_word(&said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_bridge_prints_is_read_back() {
        for (probe, word) in ALL {
            assert_eq!(probe.word(), word);
            assert_eq!(Probe::from_word(&format!("{word}\n")), probe);
        }
        assert_eq!(Probe::from_word("hello"), Probe::NotStarted);
        let nothing = Path::new("/no/such/kinwell-design");
        assert_eq!(run(nothing, 1, Duration::from_secs(1)), Probe::NotStarted);
    }
}
