//! Windows starts no shell scripts. A copy of this under the name `claude.exe` runs the script
//! `claude` next to it with the shell that comes with Git.

use std::path::PathBuf;
use std::process::{Command, exit};

fn main() {
    let me = std::env::current_exe().unwrap();
    let quoted = |arg: String| format!("'{}'", arg.replace('\'', r"'\''"));
    let args: Vec<String> = std::env::args().skip(1).map(quoted).collect();
    let status = Command::new(shell())
        // Git's shell would read quotes and stars in arguments from a Windows program.
        .args(["-c", r#"eval "set -- $FAKE_ARGS"; . "$0""#])
        .arg(me.with_extension("").to_str().unwrap().replace('\\', "/"))
        .env("FAKE_ARGS", args.join(" "))
        .env("FAKE_PID", std::process::id().to_string())
        .status()
        .unwrap();
    exit(status.code().unwrap_or(1));
}

fn shell() -> PathBuf {
    let output = Command::new("git").arg("--exec-path").output().unwrap();
    let inside = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    let mut found = inside.ancestors().map(|dir| dir.join("bin/sh.exe"));
    found.find(|path| path.is_file()).unwrap()
}
