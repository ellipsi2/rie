//! One run of the `claude` program.

use std::path::PathBuf;
use std::process::Stdio;

use rie_core::{Knob, Tuning};
use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::{Config, Trouble};

/// Far more than an answer needs, even when the output tells every file that was read.
const MOST: u64 = 64 << 20;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a run is for.
pub(crate) struct Task {
    pub(crate) rules: String,
    /// The shape of the answer.
    pub(crate) schema: Value,
    pub(crate) prompt: String,
    /// The folders it may read and search in. Without any it can do nothing but answer.
    pub(crate) reads: Vec<PathBuf>,
}

/// Returns the answer in the shape the task asks for, not yet checked against the moment.
pub(crate) async fn claude(
    config: &Config,
    tuning: &Tuning,
    task: &Task,
) -> Result<Value, Trouble> {
    let program = find(config).ok_or(Trouble::NotInstalled)?;
    std::fs::create_dir_all(&config.folder).map_err(|_| Trouble::Failed)?;
    let tools = if task.reads.is_empty() {
        ""
    } else {
        "Read,Glob,Grep"
    };
    let mut command = Command::new(program);
    // Windows would open a console for it.
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    for folder in &task.reads {
        command.arg("--add-dir").arg(folder);
    }
    let mut child = command
        .args(["-p", "--output-format", "json"])
        .args(["--json-schema", &task.schema.to_string()])
        .args(["--system-prompt", &task.rules])
        .args(["--model", tuning.get(Knob::Model)])
        .args(["--effort", tuning.get(Knob::Effort)])
        // No CLAUDE.md, skills, plugins, hooks, MCP servers or memory, but the user's sign-in.
        .args(["--safe-mode", "--setting-sources", "user"])
        .args(["--strict-mcp-config", "--disable-slash-commands"])
        // The user's own settings can allow more, so the mode is named: outside of the folders
        // above a tool would have to ask, and nobody is there to answer.
        .args(["--tools", tools, "--permission-mode", "manual"])
        .arg("--no-session-persistence")
        // A key in the environment would be used, and billed, instead of the user's sign-in.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("CLAUDECODE")
        .current_dir(&config.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Trouble::NotInstalled)?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(Trouble::Failed);
    };

    let mut output = Vec::new();
    let mut stdout = stdout.take(MOST);
    let write = async {
        // A program that gives up early closes its end; its output says why.
        let _ = stdin.write_all(task.prompt.as_bytes()).await;
        drop(stdin);
    };
    let ((), read) = tokio::join!(write, stdout.read_to_end(&mut output));
    read.map_err(|_| Trouble::Failed)?;
    let status = child.wait().await.map_err(|_| Trouble::Failed)?;

    let outcome = Outcome::read(&output).ok_or(Trouble::Failed)?;
    match outcome.structured_output {
        Some(answer) if status.success() && !outcome.is_error => Ok(answer),
        _ => Err(outcome.trouble()),
    }
}

/// The result message, as far as it matters here.
#[derive(Deserialize)]
struct Outcome {
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    api_error_status: Option<u16>,
    #[serde(default)]
    result: String,
    #[serde(default)]
    errors: Vec<String>,
    #[serde(default)]
    structured_output: Option<Value>,
}

impl Outcome {
    fn read(output: &[u8]) -> Option<Self> {
        let output: Value = serde_json::from_slice(output).ok()?;
        // With "verbose" in the user's settings the result is the last of a list of messages.
        let result = match output {
            Value::Array(messages) => messages.into_iter().rfind(|m| m["type"] == "result")?,
            one => one,
        };
        serde_json::from_value(result).ok()
    }

    fn trouble(&self) -> Trouble {
        let says = |what: &str| {
            self.result.contains(what) || self.errors.iter().any(|error| error.contains(what))
        };
        match self.api_error_status {
            Some(401 | 403) => Trouble::NotSignedIn,
            Some(429) => Trouble::UsedUp,
            _ if says("/login") || says("Not logged in") || says("Failed to authenticate") => {
                Trouble::NotSignedIn
            }
            _ if says("You've hit your") || says("limit reached") => Trouble::UsedUp,
            _ => Trouble::Failed,
        }
    }
}

/// An app started from the Finder does not get the PATH of the user's shell. On Windows only
/// the `.exe` will do: no line break gets through the `.cmd` npm makes.
fn find(config: &Config) -> Option<PathBuf> {
    if let Some(program) = &config.program {
        return Some(program.clone());
    }
    let home = &config.home;
    #[cfg(windows)]
    let usual = [
        home.join(".local/bin"),
        home.join("AppData/Roaming/npm/node_modules/@anthropic-ai/claude-code/bin"),
        home.join(".bun/bin"),
    ];
    #[cfg(not(windows))]
    let usual = [
        home.join(".local/bin"),
        home.join(".claude/local"),
        home.join(".bun/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    usual
        .into_iter()
        .chain(std::env::split_paths(&path))
        .map(|folder| folder.join(format!("claude{}", std::env::consts::EXE_SUFFIX)))
        .find(|program| program.is_file())
}
