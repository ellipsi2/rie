//! What rie thinks with: the Claude Code on this computer, signed in as the user.
//!
//! Every turn is one run that can read in the project folders and answer, and nothing else. Each
//! run is told the recent conversation instead of resuming a session: [`State`] already keeps the
//! conversation, over restarts and with the things rie said on its own, which a resumed session
//! never saw. It also keeps old job states out of the model's sight and the user's own session
//! list clean.

mod folders;
mod prompt;
mod reflect;
mod reply;
mod run;

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use rie_core::{Agent, Input, Job, Knob, News, Report, State, Tuning, Turn};
use serde_json::Value;
use tokio::time::timeout;

use prompt::{Cause, Scene};

#[derive(Clone, Debug)]
pub struct Config {
    /// The `claude` program. `None` looks where its installers put it.
    pub program: Option<PathBuf>,
    /// An empty folder to run in, so that no project's instructions apply.
    pub folder: PathBuf,
    /// The user's home folder, where Claude Code keeps its list of projects.
    pub home: PathBuf,
    /// How long one answer may take. `None` leaves it to the user's settings.
    pub patience: Option<Duration>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            program: None,
            folder: std::env::temp_dir().join("rie-brain"),
            home: std::env::home_dir().unwrap_or_default(),
            patience: None,
        }
    }
}

pub struct Brain {
    config: Config,
    report: Report,
}

impl Brain {
    pub fn new(config: Config, report: Report) -> Self {
        Self { config, report }
    }

    /// Thinks about one turn. Leads to exactly one `Replied` or `BrainFailed`. `agents` are those
    /// that can be given a job.
    pub fn ask(&self, turn: Turn, state: &State, agents: &[Agent]) {
        let scene = Scene::new(Cause::Said(&turn), state, agents);
        self.think(scene, &state.tuning, reply::check, |reply| match reply {
            Ok(reply) => Input::Replied(reply),
            Err(trouble) => Input::BrainFailed(trouble.sentence().into()),
        });
    }

    /// Decides what follows from `news`. Leads to exactly one `Weighed` with the number `run`.
    pub fn weigh(&self, run: u64, news: News, state: &State, agents: &[Agent]) {
        let scene = Scene::new(Cause::News(&news), state, agents);
        self.think(scene, &state.tuning, reply::check_decision, move |found| {
            Input::Weighed {
                run,
                decision: found.map_err(|trouble| trouble.why().into()),
            }
        });
    }

    fn think<T: 'static>(
        &self,
        scene: Scene,
        tuning: &Tuning,
        check: fn(Value, &Scene, &[PathBuf]) -> Option<T>,
        input: impl FnOnce(Result<T, Trouble>) -> Input + Send + 'static,
    ) {
        let (config, report) = (self.config.clone(), self.report.clone());
        let tuning = tuning.clone();
        std::thread::spawn(move || report(input(think(config, &tuning, scene, check))));
    }

    /// Looks for a lesson in a job that had to be told more. Leads to exactly one `Reflected`.
    pub fn reflect(&self, job: &Job, state: &State) {
        let record = reflect::Record::new(job, state);
        let (config, report) = (self.config.clone(), self.report.clone());
        let tuning = state.tuning.clone();
        std::thread::spawn(move || {
            let thinking = async {
                let answer = run::claude(&config, &tuning, &record.task()).await?;
                Ok(record.check(answer))
            };
            // The user did not ask for this and loses nothing when it fails.
            let lesson = within(patience(&config, &tuning), thinking).unwrap_or_else(|trouble| {
                eprintln!("rie-bot: no lesson: {trouble:?}");
                None
            });
            report(Input::Reflected(lesson));
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trouble {
    NotInstalled,
    NotSignedIn,
    UsedUp,
    TooSlow,
    Failed,
}

impl Trouble {
    /// The reason alone, where nobody is there to say something again.
    fn why(self) -> &'static str {
        match self {
            Trouble::TooSlow => "생각이 너무 오래 걸려서 멈췄어요.",
            Trouble::Failed => "답을 떠올리지 못했어요.",
            other => other.sentence(),
        }
    }

    fn sentence(self) -> &'static str {
        match self {
            Trouble::NotInstalled => "Claude Code를 찾지 못했어요.",
            Trouble::NotSignedIn => "Claude Code에 로그인해 주세요.",
            Trouble::UsedUp => "Claude Code 사용 한도를 다 썼어요.",
            Trouble::TooSlow => "생각이 너무 오래 걸려서 멈췄어요. 다시 말해 주세요.",
            Trouble::Failed => "답을 떠올리지 못했어요. 다시 말해 주세요.",
        }
    }
}

fn think<T>(
    config: Config,
    tuning: &Tuning,
    scene: Scene,
    check: fn(Value, &Scene, &[PathBuf]) -> Option<T>,
) -> Result<T, Trouble> {
    let most = tuning.number(Knob::Projects);
    let thinking = async {
        let home = config.home.clone();
        // A disk that does not answer must not keep the user waiting forever.
        let (scene, folders, reads) = tokio::task::spawn_blocking(move || {
            let folders = scene.with_its_own(folders::known(&home, most));
            let reads = scene.readable(&folders);
            (scene, folders, reads)
        })
        .await
        .map_err(|_| Trouble::Failed)?;
        let task = run::Task {
            rules: prompt::rules(tuning),
            schema: reply::schema(scene.is_news),
            prompt: scene.prompt(&folders),
            reads,
        };
        let answer = run::claude(&config, tuning, &task).await?;
        check(answer, &scene, &folders).ok_or(Trouble::Failed)
    };
    within(patience(&config, tuning), thinking)
}

fn patience(config: &Config, tuning: &Tuning) -> Duration {
    let set = tuning.number(Knob::Wait).unwrap_or(300) as u64;
    config.patience.unwrap_or(Duration::from_secs(set))
}

fn within<T>(
    patience: Duration,
    thinking: impl Future<Output = Result<T, Trouble>>,
) -> Result<T, Trouble> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Trouble::Failed)?;
    let thought = runtime.block_on(async { timeout(patience, thinking).await });
    runtime.shutdown_background();
    thought.unwrap_or(Err(Trouble::TooSlow))
}
