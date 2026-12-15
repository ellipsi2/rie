use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use rie_core::State;

enum Job {
    Save(Box<State>),
    Flush(Sender<()>),
}

/// The state on disk, written by its own thread.
pub struct Store {
    jobs: Sender<Job>,
}

impl Store {
    /// Reads the state at `path`, if there is one, as it is after a restart. A file that
    /// cannot be understood is moved aside, next to it, and kept.
    pub fn open(path: PathBuf) -> (Self, Option<State>) {
        let (state, writable) = match read(&path) {
            Ok(state) => (state, true),
            Err(e) => {
                // Writing now could destroy what could not be read or moved.
                eprintln!("rie-bot: {}: {e}", path.display());
                (None, false)
            }
        };
        let (jobs, todo) = channel();
        thread::spawn(move || write_all(&todo, writable.then_some(path.as_path())));
        (Self { jobs }, state.map(State::after_restart))
    }

    pub fn save(&self, state: &State) {
        let _ = self.jobs.send(Job::Save(Box::new(state.clone())));
    }

    /// Waits until everything saved so far is on disk.
    pub fn flush(&self) {
        let (done, wait) = channel();
        if self.jobs.send(Job::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

fn read(path: &Path) -> io::Result<Option<State>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(state) => Ok(Some(state)),
        Err(e) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let aside = path.with_extension(format!("damaged-{}.json", now.as_millis()));
            fs::rename(path, &aside)?;
            eprintln!("rie-bot: {e}; kept as {}", aside.display());
            Ok(None)
        }
    }
}

fn write_all(todo: &Receiver<Job>, path: Option<&Path>) {
    while let Ok(first) = todo.recv() {
        let mut latest = None;
        let mut waiting = Vec::new();
        for job in std::iter::once(first).chain(todo.try_iter()) {
            match job {
                Job::Save(state) => latest = Some(state),
                Job::Flush(done) => waiting.push(done),
            }
        }
        if let (Some(state), Some(path)) = (latest, path)
            && let Err(e) = write(&state, path)
        {
            eprintln!("rie-bot: {}: {e}", path.display());
        }
        for done in waiting {
            let _ = done.send(());
        }
    }
}

fn write(state: &State, path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let next = path.with_extension("next");
    let mut file = File::create(&next)?;
    file.write_all(&serde_json::to_vec(state)?)?;
    file.sync_all()?;
    fs::rename(next, path)
}
