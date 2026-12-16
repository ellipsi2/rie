//! What rie thinks with: the Claude Code on this Mac, signed in as the user.
//!
//! Every turn is one short run that can do nothing but answer. Each run is told the recent
//! conversation instead of resuming a session: [`State`] already keeps the conversation, over
//! restarts and with the things rie said on its own, which a resumed session never saw. It also
//! keeps old job states out of the model's sight and the user's own session list clean.

mod folders;
mod follow;
mod prompt;
mod reflect;
mod reply;
mod run;

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use rie_core::{Input, Job, Knob, Report, State, Tuning, Turn};
use tokio::time::timeout;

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

    /// Thinks about one turn. Leads to exactly one `Replied` or `BrainFailed`.
    pub fn ask(&self, turn: Turn, state: &State) {
        let scene = prompt::Scene::new(&turn, state);
        let (config, report) = (self.config.clone(), self.report.clone());
        let tuning = state.tuning.clone();
        std::thread::spawn(move || {
            report(match think(config, &tuning, scene) {
                Ok(reply) => Input::Replied(reply),
                Err(trouble) => Input::BrainFailed(trouble.sentence().into()),
            });
        });
    }

    /// Looks at a job whose turn ended. Leads to exactly one `Examined`.
    pub fn examine(&self, job: &Job, round: u64, state: &State) {
        let look = follow::Look::new(job, state);
        let (config, report) = (self.config.clone(), self.report.clone());
        let (id, tuning) = (job.id, state.tuning.clone());
        std::thread::spawn(move || {
            let thinking = async {
                let answer = run::claude(&config, &tuning, &look.task()).await?;
                follow::check(answer).ok_or(Trouble::Failed)
            };
            let finding = within(patience(&config, &tuning), thinking);
            report(Input::Examined {
                job: id,
                round,
                finding: finding.map_err(|trouble| trouble.why().into()),
            });
        });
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

fn think(
    config: Config,
    tuning: &Tuning,
    scene: prompt::Scene,
) -> Result<rie_core::Reply, Trouble> {
    let most = tuning.number(Knob::Projects);
    let thinking = async {
        let home = config.home.clone();
        // A disk that does not answer must not keep the user waiting forever.
        let folders = tokio::task::spawn_blocking(move || folders::known(&home, most))
            .await
            .map_err(|_| Trouble::Failed)?;
        let folders = scene.with_its_own(folders);
        let task = run::Task {
            rules: prompt::rules(tuning),
            schema: reply::schema(),
            prompt: scene.prompt(&folders),
        };
        let answer = run::claude(&config, tuning, &task).await?;
        reply::check(answer, &scene, &folders).ok_or(Trouble::Failed)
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
