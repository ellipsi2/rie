//! The folder a job works in: a Git worktree of its own, or the project itself outside Git.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use rie_core::JobId;

use crate::config;

/// Makes the folder for a new job out of `from`, which is its project or the folder of another
/// job, as of the commit that is checked out there. `carry` takes along what is not committed yet.
pub fn make(
    data_dir: &Path,
    from: &Path,
    job: JobId,
    title: &str,
    carry: bool,
) -> Result<PathBuf, String> {
    let project = real(from).map_err(|_| "프로젝트 폴더를 찾지 못했어요.".to_owned())?;
    let Some((top, inside)) = repository(&project)? else {
        return Ok(project);
    };
    if !git(&top, &["rev-parse", "--verify", "--quiet", "HEAD"])?
        .status
        .success()
    {
        return Err("이 저장소에는 아직 커밋이 없어서 작업 폴더를 만들지 못했어요.".into());
    }
    let root = data_dir.join("worktrees");
    fs::create_dir_all(&root).map_err(|_| not_made())?;
    let root = real(&root).map_err(|_| not_made())?;

    let name = short_name(title, job);
    let (folder, branch) = (1..100)
        .map(|n| match n {
            1 => name.clone(),
            n => format!("{name}-{n}"),
        })
        .map(|name| (root.join(&name), format!("rie/{name}")))
        .find(|(folder, branch)| !folder.exists() && !has_branch(&top, branch))
        .ok_or_else(not_made)?;
    let path = folder.to_str().ok_or_else(not_made)?;
    let made = git(
        &top,
        &["worktree", "add", "--no-track", "-b", &branch, path, "HEAD"],
    )?;
    if !made.status.success() {
        return Err(not_made());
    }
    if carry && carry_changes(&top, &folder).is_none() {
        // Starting without them would hand the agent another project than the user sees.
        let _ = git(&top, &["worktree", "remove", "--force", path]);
        let _ = git(&top, &["branch", "-D", &branch]);
        return Err("커밋하지 않은 변경을 작업 폴더로 가져오지 못했어요.".into());
    }
    // Joining nothing would leave a slash at the end.
    let workdir = match inside.as_os_str().is_empty() {
        true => folder.clone(),
        false => folder.join(inside),
    };
    if !workdir.is_dir() {
        remove(data_dir, &folder);
        return Err("프로젝트 폴더가 아직 커밋되지 않아서 작업 폴더를 만들지 못했어요.".into());
    }
    Ok(workdir)
}

/// Copies every uncommitted change and new file of `top` into `folder`. Nothing in `top` is
/// touched, its index included.
fn carry_changes(top: &Path, folder: &Path) -> Option<()> {
    // Written out because a user's settings can change the shape of a patch.
    let changes = git(
        top,
        &[
            "diff",
            "HEAD",
            "--binary",
            "--full-index",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=all",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ],
    )
    .ok()
    .filter(|output| output.status.success())?
    .stdout;
    if !changes.is_empty() {
        let mut apply = command(folder, &["apply", "--binary", "--whitespace=nowarn", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let written = apply.stdin.take()?.write_all(&changes);
        let applied = apply.wait().ok()?;
        if written.is_err() || !applied.success() {
            return None;
        }
    }
    let new = git(top, &["ls-files", "--others", "--exclude-standard", "-z"])
        .ok()
        .filter(|output| output.status.success())?
        .stdout;
    for name in new.split(|b| *b == 0).filter(|name| !name.is_empty()) {
        let name = named(name)?;
        let (from, to) = (top.join(name), folder.join(name));
        let kind = fs::symlink_metadata(&from).ok()?.file_type();
        fs::create_dir_all(to.parent()?).ok()?;
        if kind.is_symlink() {
            copy_link(&from, &to).ok()?;
        } else if kind.is_file() {
            fs::copy(&from, &to).ok()?;
        }
        // A folder here is another repository inside this one. Git does not look into it.
    }
    Some(())
}

/// The path Git wrote as `name`.
#[cfg(unix)]
fn named(name: &[u8]) -> Option<&Path> {
    use std::os::unix::ffi::OsStrExt;
    Some(Path::new(std::ffi::OsStr::from_bytes(name)))
}

#[cfg(windows)]
fn named(name: &[u8]) -> Option<&Path> {
    std::str::from_utf8(name).ok().map(Path::new)
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

/// Fails unless Windows lets the user make links, which takes its developer mode.
#[cfg(windows)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let target = fs::read_link(from)?;
    match from.is_dir() {
        true => symlink_dir(target, to),
        false => symlink_file(target, to),
    }
}

/// The one true path of `path`. On Windows it is in the form that Git and the agents take,
/// without the `\\?\` in front.
fn real(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// Removes a worktree made by [`make`] unless something in it exists nowhere else. The
/// branch stays.
pub fn remove(data_dir: &Path, workdir: &Path) {
    let _ = try_remove(data_dir, workdir);
}

fn try_remove(data_dir: &Path, workdir: &Path) -> Option<()> {
    let root = real(&data_dir.join("worktrees")).ok()?;
    let inside = real(workdir).ok()?;
    let name = inside.strip_prefix(&root).ok()?.components().next()?;
    let folder = root.join(name);
    let ask = |args: &[&str]| {
        let output = git(&folder, args).ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        output.status.success().then(|| text.trim().to_owned())
    };
    // Asked here as well because a user's settings can hide new files from Git's own check.
    let status = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ];
    if !ask(&status)?.is_empty() {
        return None;
    }
    // Commits made on no branch would go with the worktree.
    if ask(&["for-each-ref", "--contains", "HEAD", "refs/heads"])?.is_empty() {
        return None;
    }
    let main = ask(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    git(Path::new(&main), &["worktree", "remove", folder.to_str()?]).ok()?;
    Some(())
}

/// The top of the repository that holds `project` and the way from there to `project`.
fn repository(project: &Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let found = git(project, &["rev-parse", "--show-toplevel"])?;
    if found.status.success() {
        let top = String::from_utf8(found.stdout).map_err(|_| not_made())?;
        let top = PathBuf::from(top.trim_end_matches('\n'));
        let top = real(&top).map_err(|_| not_made())?;
        let inside = project.strip_prefix(&top).map_err(|_| not_made())?;
        return Ok(Some((top.clone(), inside.to_owned())));
    }
    // A repository Git cannot read is not the same as no repository.
    let looks_like_one = project.ancestors().any(|dir| dir.join(".git").exists());
    let says_none = String::from_utf8_lossy(&found.stderr).contains("not a git repository");
    if looks_like_one || !says_none {
        return Err("Git 저장소를 읽지 못해서 작업 폴더를 만들지 못했어요.".into());
    }
    Ok(None)
}

fn has_branch(top: &Path, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    git(top, &["show-ref", "--verify", "--quiet", &name]).is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) -> Result<Output, String> {
    command(dir, args)
        .output()
        .map_err(|_| "Git을 실행하지 못했어요.".into())
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    command.env("PATH", config::path()).env("LC_ALL", "C");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
    );
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        command.env_remove(name);
    }
    command
}

/// The Latin words of the title and the number of the job, `login-fix-12`.
fn short_name(title: &str, job: JobId) -> String {
    let mut name = String::new();
    for word in title.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !word.is_empty() && name.len() + word.len() < 30 {
            name.push_str(&word.to_ascii_lowercase());
            name.push('-');
        }
    }
    format!("{name}{}", job.0)
}

fn not_made() -> String {
    "작업 폴더를 만들지 못했어요.".into()
}
