//! The folders the user works in, as Claude Code remembers them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use serde::de::IgnoredAny;

/// The rest of the file holds account details and is skipped while reading.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Remembered {
    projects: HashMap<PathBuf, IgnoredAny>,
}

/// Existing project folders, the most recently used first, `most` at most.
pub(crate) fn known(home: &Path, most: Option<usize>) -> Vec<PathBuf> {
    let remembered: Remembered = fs::read(home.join(".claude.json"))
        .ok()
        .and_then(|file| serde_json::from_slice(&file).ok())
        .unwrap_or_default();
    let mut folders: Vec<_> = remembered
        .projects
        .into_keys()
        .filter(|folder| is_project(folder, home))
        .map(|folder| (last_used(&folder, home), folder))
        .collect();
    folders.sort_by(|(a, a_path), (b, b_path)| b.cmp(a).then_with(|| a_path.cmp(b_path)));

    // One folder can be remembered under two names when a link leads to it.
    let mut seen = HashSet::new();
    folders
        .into_iter()
        .map(|(_, folder)| folder)
        .filter(|folder| fs::canonicalize(folder).is_ok_and(|real| seen.insert(real)))
        .take(most.unwrap_or(usize::MAX))
        .collect()
}

fn is_project(folder: &Path, home: &Path) -> bool {
    #[cfg(windows)]
    let scratch = [std::env::temp_dir(), home.join("AppData")];
    #[cfg(not(windows))]
    let scratch = [
        "/tmp".into(),
        "/private/tmp".into(),
        "/var/folders".into(),
        "/private/var/folders".into(),
        home.join("Library"),
    ];
    let scratch = scratch.iter().any(|place| is_in(folder, place));
    folder.is_absolute()
        && !scratch
        && !is_in(home, folder)
        && folder.is_dir()
        // In a linked worktree, such as the one a job runs in, `.git` is a file.
        && !folder.join(".git").is_file()
}

fn is_in(folder: &Path, place: &Path) -> bool {
    // Windows takes a path in any case, and Claude Code keeps it as it was typed.
    #[cfg(windows)]
    let [folder, place] = [folder, place].map(|path| path.as_os_str().to_ascii_lowercase());
    Path::new(&folder).starts_with(Path::new(&place))
}

/// Claude Code keeps the conversations of a project in a folder named after it, which changes
/// with every new conversation.
fn last_used(folder: &Path, home: &Path) -> Option<SystemTime> {
    let name: String = folder
        .to_str()?
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let conversations = home.join(".claude/projects").join(name);
    fs::metadata(conversations).ok()?.modified().ok()
}
