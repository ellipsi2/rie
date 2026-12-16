use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rie_core::Agent;

#[derive(Clone, Debug)]
pub struct Config {
    /// Worktrees are made in its `worktrees` folder.
    pub data_dir: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub agy: PathBuf,
}

impl Config {
    /// Looks in the usual places as well as on `PATH`, which is nearly empty in an app
    /// opened from Finder. A program that is not found keeps its most usual path, and a
    /// job that needs it fails with a sentence saying so.
    pub fn find() -> Self {
        let home = home();
        let apps = [PathBuf::from("/Applications"), home.join("Applications")];
        let in_chatgpt = apps.map(|a| a.join("ChatGPT.app/Contents/Resources/codex-cli/bin/codex"));
        let local = home.join(".local/bin");
        Self {
            data_dir: home.join("Library/Application Support/rie-bot"),
            claude: find("claude", &[]).unwrap_or_else(|| local.join("claude")),
            codex: find("codex", &in_chatgpt).unwrap_or_else(|| in_chatgpt[0].clone()),
            agy: find("agy", &[]).unwrap_or_else(|| local.join("agy")),
        }
    }

    /// The agents whose program is on this Mac now.
    pub fn installed(&self) -> Vec<Agent> {
        let mut all = Agent::ALL.to_vec();
        all.retain(|agent| self.program(*agent).is_file());
        all
    }

    pub(crate) fn program(&self, agent: Agent) -> &Path {
        match agent {
            Agent::ClaudeCode => &self.claude,
            Agent::Codex => &self.codex,
            Agent::Antigravity => &self.agy,
        }
    }
}

fn home() -> PathBuf {
    env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

fn find(name: &str, also: &[PathBuf]) -> Option<PathBuf> {
    folders()
        .into_iter()
        .map(|dir| dir.join(name))
        .chain(also.iter().cloned())
        .find(|path| path.is_file())
}

/// What is on `PATH`, then the places where tools are usually installed.
fn folders() -> Vec<PathBuf> {
    let home = home();
    let mut all: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    let usual = [".local/bin", ".cargo/bin", ".bun/bin"].map(|dir| home.join(dir));
    let shared = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ];
    for dir in usual.into_iter().chain(shared.map(PathBuf::from)) {
        if !all.contains(&dir) {
            all.push(dir);
        }
    }
    all
}

/// The `PATH` given to every child.
pub(crate) fn path() -> OsString {
    env::join_paths(folders()).unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default())
}
