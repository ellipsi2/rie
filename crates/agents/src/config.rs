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
        let places = Places::new();
        let pick = |name, also: &[PathBuf], usual: PathBuf| find(name, also).unwrap_or(usual);
        Self {
            data_dir: data_dir(),
            claude: pick("claude", &places.claude, places.usual_claude),
            codex: pick("codex", &places.codex, places.usual_codex),
            agy: pick("agy", &[], places.usual_agy),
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

/// Where each tool is when it is not on `PATH`, and where it would be expected.
struct Places {
    claude: Vec<PathBuf>,
    codex: Vec<PathBuf>,
    usual_claude: PathBuf,
    usual_codex: PathBuf,
    usual_agy: PathBuf,
}

impl Places {
    #[cfg(not(windows))]
    fn new() -> Self {
        let home = home();
        let apps = [PathBuf::from("/Applications"), home.join("Applications")];
        let in_chatgpt = apps.map(|a| a.join("ChatGPT.app/Contents/Resources/codex-cli/bin/codex"));
        let local = home.join(".local/bin");
        Self {
            claude: Vec::new(),
            usual_codex: in_chatgpt[0].clone(),
            codex: in_chatgpt.into(),
            usual_claude: local.join("claude"),
            usual_agy: local.join("agy"),
        }
    }

    #[cfg(windows)]
    fn new() -> Self {
        let npm = roaming().join("npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe");
        Self {
            claude: vec![npm],
            codex: Vec::new(),
            usual_claude: home().join(".local/bin/claude.exe"),
            usual_codex: local().join(CODEX).join("codex.exe"),
            usual_agy: local().join(AGY).join("agy.exe"),
        }
    }
}

/// Where the installers of Codex and Antigravity put them, inside the local app data.
#[cfg(windows)]
const CODEX: &str = "Programs/OpenAI/Codex/bin";
#[cfg(windows)]
const AGY: &str = "agy/bin";

/// Where rie keeps its state and the folders of its jobs.
pub fn data_dir() -> PathBuf {
    #[cfg(not(windows))]
    return home().join("Library/Application Support/rie-bot");
    #[cfg(windows)]
    return local().join("rie-bot");
}

fn home() -> PathBuf {
    env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(windows)]
fn local() -> PathBuf {
    env::var_os("LOCALAPPDATA").map_or_else(|| home().join("AppData/Local"), PathBuf::from)
}

#[cfg(windows)]
fn roaming() -> PathBuf {
    env::var_os("APPDATA").map_or_else(|| home().join("AppData/Roaming"), PathBuf::from)
}

/// How the file of a program ends. npm leaves only a `.cmd` for one written in JavaScript.
const ENDINGS: &[&str] = if cfg!(windows) {
    &[".exe", ".cmd"]
} else {
    &[""]
};

fn find(name: &str, also: &[PathBuf]) -> Option<PathBuf> {
    let folders = folders();
    ENDINGS.iter().find_map(|ending| {
        folders
            .iter()
            .map(|dir| dir.join(format!("{name}{ending}")))
            .chain(also.iter().cloned())
            .find(|path| path.is_file())
    })
}

/// What is on `PATH`, then the places where tools are usually installed.
fn folders() -> Vec<PathBuf> {
    let home = home();
    let mut all: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    let usual = [".local/bin", ".cargo/bin", ".bun/bin"].map(|dir| home.join(dir));
    #[cfg(windows)]
    let shared = [
        local().join(CODEX),
        local().join(AGY),
        roaming().join("npm"),
    ];
    #[cfg(not(windows))]
    let shared = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ]
    .map(PathBuf::from);
    for dir in usual.into_iter().chain(shared) {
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
