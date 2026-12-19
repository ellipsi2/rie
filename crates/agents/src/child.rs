//! One running program, its lines coming and going on threads of their own.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde_json::Value;

use crate::config;
use crate::group::Group;

/// How much of what a program complained about is kept.
const COMPLAINT: usize = 4096;

pub enum FromChild {
    Line(Value),
    /// It closed its output.
    Silent,
    /// It closed its error output, so [`Child::complaint`] is whole.
    Mute,
    Exited,
}

pub struct Child {
    group: Group,
    input: Option<Sender<Value>>,
    complaint: Arc<Mutex<Vec<u8>>>,
}

impl Child {
    pub fn start(
        program: &Path,
        args: &[String],
        workdir: &Path,
        tell: impl Fn(FromChild) + Clone + Send + 'static,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(workdir)
            .env("PATH", config::path())
            // Set when rie itself was started from a Claude Code session.
            .env_remove("CLAUDECODE")
            // Makes Claude Code say when no further turn follows.
            .env("CLAUDE_CODE_SDK_READS_SESSION_STATE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // A Windows path in it means nothing to the shells that read it.
        #[cfg(unix)]
        command.env("PWD", workdir);
        let (mut child, group) = Group::spawn(&mut command)?;
        let complaint = Arc::new(Mutex::new(Vec::new()));

        let (input, lines) = mpsc::channel::<Value>();
        if let Some(mut stdin) = child.stdin.take() {
            thread::spawn(move || {
                for line in lines {
                    if writeln!(stdin, "{line}")
                        .and_then(|()| stdin.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            let tell = tell.clone();
            thread::spawn(move || {
                let mut stdout = BufReader::new(stdout);
                let mut line = Vec::new();
                while stdout.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                    if let Ok(line) = serde_json::from_slice(&line) {
                        tell(FromChild::Line(line));
                    }
                    line.clear();
                }
                tell(FromChild::Silent);
            });
        }
        if let Some(mut stderr) = child.stderr.take() {
            let (complaint, tell) = (complaint.clone(), tell.clone());
            thread::spawn(move || {
                let mut piece = [0; 1024];
                while let Ok(n @ 1..) = stderr.read(&mut piece) {
                    let mut kept = complaint.lock().unwrap_or_else(PoisonError::into_inner);
                    kept.extend_from_slice(&piece[..n]);
                    let extra = kept.len().saturating_sub(COMPLAINT);
                    kept.drain(..extra);
                }
                tell(FromChild::Mute);
            });
        }
        thread::spawn(move || {
            let _ = child.wait();
            tell(FromChild::Exited);
        });
        Ok(Self {
            group,
            input: Some(input),
            complaint,
        })
    }

    pub fn send(&self, line: Value) {
        if let Some(input) = &self.input {
            let _ = input.send(line);
        }
    }

    /// Closes its input once everything sent has been written.
    pub fn hang_up(&mut self) {
        self.input = None;
    }

    pub fn complaint(&self) -> String {
        let kept = self
            .complaint
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&kept).into_owned()
    }

    pub fn ask_to_exit(&self) {
        self.group.ask_to_exit();
    }

    /// Ends it and everything it started.
    pub fn kill(&self) {
        self.group.kill();
    }
}
