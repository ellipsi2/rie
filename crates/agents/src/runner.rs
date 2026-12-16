use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rie_core::{Agent, ApprovalId, Body, Job, JobId, Report};

use crate::Config;
use crate::worker::{Command, Event, Source, Worker};

/// How long closing the app waits for the agents to exit.
const FAREWELL: Duration = Duration::from_secs(3);

/// Runs every job in a session of its own. No method waits for an agent; what happens
/// arrives as `Input::Agent` through the [`Report`]. Dropping it ends all sessions.
pub struct Runner {
    config: Arc<Config>,
    report: Report,
    jobs: Mutex<Jobs>,
}

#[derive(Default)]
struct Jobs {
    live: HashMap<JobId, Desk>,
    /// Forgotten jobs that are still being tidied up.
    leaving: Vec<Desk>,
}

/// Where one worker takes its orders.
struct Desk {
    orders: Sender<Event>,
    worker: JoinHandle<()>,
}

impl Desk {
    fn order(&self, command: Command) {
        let _ = self.orders.send(Event::Command(command));
    }
}

impl Runner {
    pub fn new(config: Config, report: Report) -> Self {
        Self {
            config: Arc::new(config),
            report,
            jobs: Mutex::default(),
        }
    }

    /// The agents that can be given a job now.
    pub fn installed(&self) -> Vec<Agent> {
        self.config.installed()
    }

    /// `source` is what the job's worktree is made from.
    pub fn start(
        &self,
        job: JobId,
        agent: Agent,
        project: PathBuf,
        title: String,
        prompt: String,
        source: Source,
    ) {
        let worker = |orders| {
            Worker::new(job, agent, project, title, None, None, orders).beginning_from(source)
        };
        let command = Command::Tell {
            from_start: prompt.clone(),
            text: prompt,
        };
        self.order(job, Some(worker), command);
    }

    /// Continues the live session, or `job.session` in `job.workdir` when it has ended.
    /// `source` is as in [`Runner::start`], for a job that has no folder yet.
    pub fn tell(&self, job: &Job, text: String, source: Source) {
        let worker = |orders| {
            Worker::new(
                job.id,
                job.agent,
                job.project.clone(),
                job.title.clone(),
                job.workdir.clone(),
                job.session.clone(),
                orders,
            )
            .beginning_from(source)
        };
        let from_start = told_so_far(job, &text);
        self.order(job.id, Some(worker), Command::Tell { text, from_start });
    }

    /// The only way an agent ever gets a yes. Nothing happens when the request is gone.
    pub fn answer(&self, job: JobId, approval: ApprovalId, allow: bool) {
        self.order(job, NOBODY, Command::Answer { approval, allow });
    }

    /// Ends the session. [`Runner::tell`] continues it later.
    pub fn stop(&self, job: JobId) {
        self.order(job, NOBODY, Command::Stop);
    }

    /// Ends the session and removes its worktree if nothing in it would be lost.
    pub fn forget(&self, job: Job) {
        let id = job.id;
        let worker = |orders| {
            Worker::new(
                id,
                job.agent,
                job.project,
                job.title,
                job.workdir,
                job.session,
                orders,
            )
        };
        self.order(id, Some(worker), Command::Forget);
        let mut jobs = self.jobs();
        jobs.leaving.retain(|desk| !desk.worker.is_finished());
        if let Some(desk) = jobs.live.remove(&id) {
            jobs.leaving.push(desk);
        }
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes `command` to the job's worker, hiring one if there is none.
    fn order(
        &self,
        job: JobId,
        worker: Option<impl FnOnce(Sender<Event>) -> Worker>,
        command: Command,
    ) {
        let mut jobs = self.jobs();
        let desk = match jobs.live.entry(job) {
            Entry::Occupied(desk) => desk.into_mut(),
            Entry::Vacant(place) => {
                let Some(worker) = worker else {
                    return;
                };
                let (orders, events) = mpsc::channel();
                let worker = worker(orders.clone());
                let (config, report) = (self.config.clone(), self.report.clone());
                let worker = thread::spawn(move || worker.run(&config, &report, &events));
                place.insert(Desk { orders, worker })
            }
        };
        desk.order(command);
    }
}

/// Everything the job was told for the user, ending with `text`.
fn told_so_far(job: &Job, text: &str) -> String {
    let mut told: Vec<&str> = job
        .told()
        .filter_map(|message| match &message.body {
            Body::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if told.last() != Some(&text) {
        told.push(text);
    }
    told.join("\n\n")
}

const NOBODY: Option<fn(Sender<Event>) -> Worker> = None;

impl Drop for Runner {
    fn drop(&mut self) {
        let mut jobs = std::mem::take(&mut *self.jobs());
        let desks: Vec<Desk> = jobs
            .live
            .drain()
            .map(|(_, desk)| desk)
            .chain(jobs.leaving)
            .collect();
        for desk in &desks {
            desk.order(Command::Quit);
        }
        let until = Instant::now() + FAREWELL;
        while Instant::now() < until && desks.iter().any(|desk| !desk.worker.is_finished()) {
            thread::sleep(Duration::from_millis(5));
        }
    }
}
