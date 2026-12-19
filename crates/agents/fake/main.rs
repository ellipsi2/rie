//! Plays Claude Code, Codex or Antigravity, whichever its arguments ask for. What it does
//! is written in the prompt, one step per line:
//!
//! - `say TEXT`, `write FILE TEXT`
//! - `run COMMAND` runs it without asking
//! - `ask COMMAND` runs it only after a yes, `take-back COMMAND` withdraws the request
//! - `leave COMMAND` asks and goes on, `again COMMAND` asks under the same number
//! - `recall` says every prompt of this session, `pid` its process id
//! - `unchecked` ends the turn the way Claude Code does when its safety check gave no verdict
//! - `helper` starts a program of its own and says the id of that
//! - `hang` works until interrupted, `stubborn` ignores that, `crash` exits
//!
//! Everything it hears is kept in `heard.jsonl` next to the name it was started by.

mod voices;

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use voices::{Acp, Claude, Codex, Heard, Voice};

struct Fake {
    voice: Box<dyn Voice>,
    home: PathBuf,
    lines: Receiver<Value>,
    prompts: VecDeque<String>,
    stubborn: bool,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let home = Path::new(&args[0]).parent().unwrap().to_owned();
    let signed_in = !home.join("signed-out").exists();
    let after = |name: &str| {
        let at = args.iter().position(|arg| arg == name)?;
        args.get(at + 1).cloned()
    };
    let voice: Box<dyn Voice> = match args[1].as_str() {
        "-p" => {
            assert_eq!(after("--permission-mode").as_deref(), Some("auto"));
            let resumes = after("--resume");
            let session = resumes.clone().or(after("--session-id")).unwrap();
            if resumes.is_some() && !home.join(&session).exists() {
                eprintln!("No conversation found with session ID: {session}");
                process::exit(1);
            }
            Box::new(Claude::new(session, signed_in))
        }
        "app-server" => Box::new(Codex::new(home.clone(), signed_in)),
        "acp" => Box::new(Acp::new(home.clone(), signed_in)),
        other => panic!("unknown: {other}"),
    };
    let (tell, lines) = mpsc::channel();
    let heard = home.join("heard.jsonl");
    thread::spawn(move || {
        let mut heard = OpenOptions::new()
            .create(true)
            .append(true)
            .open(heard)
            .unwrap();
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            writeln!(heard, "{line}").unwrap();
            let _ = tell.send(serde_json::from_str(&line).unwrap());
        }
    });
    Fake {
        voice,
        home,
        lines,
        prompts: VecDeque::new(),
        stubborn: false,
    }
    .live();
}

impl Fake {
    fn live(&mut self) {
        loop {
            while self.prompts.is_empty() {
                self.listen();
            }
            self.voice.begin();
            let mut finished = true;
            while let Some(prompt) = self.prompts.pop_front() {
                self.remember(&prompt);
                finished = prompt
                    .lines()
                    .filter(|step| !step.is_empty())
                    .all(|step| self.step(step));
                if !finished {
                    self.prompts.clear();
                }
                // Anything said meanwhile belongs to this turn.
                while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(20)) {
                    self.take(&line);
                }
            }
            self.voice.end(finished);
        }
    }

    /// Waits for one line. The end of input is the end of the program.
    fn listen(&mut self) -> Option<Heard> {
        match self.lines.recv() {
            Ok(line) => self.take(&line),
            Err(_) if self.stubborn => loop {
                thread::sleep(Duration::from_secs(1));
            },
            Err(_) => process::exit(0),
        }
    }

    fn take(&mut self, line: &Value) -> Option<Heard> {
        let heard = self.voice.hear(line);
        if let Some(Heard::Prompt(text)) = &heard {
            self.prompts.push_back(text.clone());
        }
        heard
    }

    fn memory(&self) -> PathBuf {
        self.home.join(self.voice.session())
    }

    fn remember(&self, prompt: &str) {
        let mut memory = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.memory())
            .unwrap();
        writeln!(memory, "{prompt}").unwrap();
    }

    /// Returns whether to go on with the turn.
    fn step(&mut self, step: &str) -> bool {
        let (what, rest) = step.split_once(' ').unwrap_or((step, ""));
        match what {
            "say" => self.voice.say(rest),
            "write" => {
                let (name, text) = rest.split_once(' ').unwrap();
                let path = std::env::current_dir().unwrap().join(name);
                let old = fs::read_to_string(&path).unwrap_or_default();
                let new = format!("{text}\n");
                fs::write(&path, &new).unwrap();
                self.voice.wrote(&path, &old, &new);
            }
            "run" => {
                self.voice.run(rest, false);
                shell(rest);
                self.voice.run(rest, true);
            }
            "unchecked" => self.voice.leave_unchecked(),
            "leave" => self.voice.ask(rest),
            "ask" | "again" => {
                if what == "again" {
                    self.voice.recount();
                }
                self.voice.ask(rest);
                let allowed = loop {
                    match self.listen() {
                        Some(Heard::Answer(allowed)) => break allowed,
                        Some(Heard::Interrupt) => return false,
                        _ => {}
                    }
                };
                if allowed {
                    shell(rest);
                }
                self.voice.say(if allowed { "allowed" } else { "refused" });
            }
            "take-back" => {
                self.voice.ask(rest);
                self.voice.take_back();
            }
            "recall" => {
                let memory = fs::read_to_string(self.memory()).unwrap();
                self.voice.say(memory.trim_end());
            }
            "helper" => {
                let helper = Command::new(unix_tool("usr/bin/sleep"))
                    .arg("600")
                    .stdout(Stdio::null())
                    .spawn();
                self.voice.say(&helper.unwrap().id().to_string());
            }
            "pid" => self.voice.say(&process::id().to_string()),
            "hang" => {
                while !matches!(self.listen(), Some(Heard::Interrupt)) {}
                return false;
            }
            "stubborn" => {
                self.stubborn = true;
                loop {
                    self.listen();
                }
            }
            "crash" => process::exit(3),
            other => panic!("unknown step: {other}"),
        }
        true
    }
}

/// Runs a command without the input of the fake. The shell on Windows asks what its input is
/// when it starts, and gets no answer while the fake waits for a line on it.
fn shell(command: &str) {
    let mut shell = Command::new(unix_tool("bin/sh"));
    shell.args(["-c", command]).stdin(Stdio::null());
    shell.status().unwrap();
}

/// On Windows, where Git keeps the tool. Only Git itself has to be on `PATH` there.
#[cfg(windows)]
fn unix_tool(place: &str) -> PathBuf {
    let output = Command::new("git").arg("--exec-path").output().unwrap();
    let inside = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    let mut found = inside
        .ancestors()
        .map(|dir| dir.join(format!("{place}.exe")));
    found.find(|path| path.is_file()).unwrap()
}

#[cfg(not(windows))]
fn unix_tool(place: &str) -> &std::ffi::OsStr {
    Path::new(place).file_name().unwrap()
}
