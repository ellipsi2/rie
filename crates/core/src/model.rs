use std::borrow::Cow;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::ClaudeCode, Agent::Codex, Agent::Antigravity];

    pub fn name(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MessageId(pub u64);

/// Names one request. A request is always looked up together with its [`JobId`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApprovalId(pub String);

/// Something a tool's own safety mode handed to a person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub id: ApprovalId,
    /// The agent's one-line reason, if it gave one.
    pub reason: Option<String>,
    /// The exact command or change, shown as code.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speaker {
    User,
    Rie,
    Agent(Agent),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Body {
    Text(String),
    Change(FileChange),
    /// A step of the work that is over. A change to a file is a [`Body::Change`] instead.
    Did(Work),
    /// The buttons show only while `approval` is still pending on `job`.
    Ask {
        job: JobId,
        approval: Approval,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    /// Unified diff lines, each starting with `+`, `-` or a space.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Deed {
    Read,
    Search,
    Run,
    Edit,
    Web,
    Tool,
}

impl Deed {
    /// The words for it while it goes on.
    pub fn going_on(self) -> &'static str {
        match self {
            Deed::Read => "파일 읽는 중",
            Deed::Search => "검색하는 중",
            Deed::Run => "명령 실행 중",
            Deed::Edit => "파일 고치는 중",
            Deed::Web => "웹 보는 중",
            Deed::Tool => "도구 쓰는 중",
        }
    }

    /// The words for it once it is over.
    pub fn over(self) -> &'static str {
        match self {
            Deed::Read => "파일 읽기",
            Deed::Search => "검색",
            Deed::Run => "명령 실행",
            Deed::Edit => "파일 고치기",
            Deed::Web => "웹 보기",
            Deed::Tool => "도구 사용",
        }
    }
}

/// One step of an agent's work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub deed: Deed,
    /// The file, the command or whatever else it is about, on one line.
    pub what: String,
}

/// Work an agent is in the middle of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The id its tool gave.
    pub id: String,
    pub work: Work,
    /// Local time as `HH:MM`.
    pub since: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub from: Speaker,
    /// Local time as `HH:MM`.
    pub time: String,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Working,
    /// The agent's turn ended before anyone knows the job is complete: rie is looking at how it
    /// ended, or waiting to send the job on.
    Checking,
    Done,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub agent: Agent,
    pub title: String,
    /// The folder the user means by the project.
    pub project: PathBuf,
    /// Where the agent works: a worktree of `project`, or `project` itself outside Git.
    pub workdir: Option<PathBuf>,
    /// The agent's own session id, needed to continue it later.
    pub session: Option<String>,
    pub phase: Phase,
    #[serde(default)]
    pub after: Option<Base>,
    /// How rie drives the job on by itself.
    #[serde(default)]
    pub care: Care,
    /// Oldest first. Empty unless `phase` is `Working`.
    pub asks: Vec<Approval>,
    pub log: Vec<Message>,
    /// What the agent is in the middle of, oldest first. Empty unless `phase` is `Working`.
    #[serde(skip)]
    pub doing: Vec<Step>,
}

/// The ended job that a new one takes over from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    pub job: JobId,
    /// Where it worked. The new job begins from all that is in there, committed or not.
    pub folder: PathBuf,
}

/// What rie did to bring one job to its end without being asked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Care {
    /// Counts the ends of turns, so that what belongs to an older one is known as late.
    pub(crate) round: u64,
    /// Why the last turn broke off; `None` when the agent ended it in order.
    pub halt: Option<Halt>,
    /// Whether the job stands still until a set time.
    pub waits: bool,
    /// Whether rie, not the user, set off this turn.
    pub(crate) spurred: bool,
    /// How many turns in a row rie brought about in which nothing worked.
    pub(crate) idle: usize,
    /// Whether a step worked in this turn.
    pub(crate) moved: bool,
    /// The reason for waiting the user was already told.
    pub(crate) told: Option<String>,
    /// What rie said to the job after looking at its work.
    pub(crate) nudges: Vec<MessageId>,
    /// The set words that only started the job again, when nobody looked at its work.
    pub(crate) restarts: Vec<MessageId>,
}

impl Care {
    /// Turns without a step that worked, after which the same agent is not sent on again.
    const IDLE: usize = 3;

    pub fn stuck(&self) -> bool {
        self.idle >= Self::IDLE
    }

    /// Whether rie said this on its own. Everything else it said was for the user.
    pub fn is_nudge(&self, message: MessageId) -> bool {
        self.nudges.contains(&message) || self.is_restart(message)
    }

    /// Whether these are the set words that only started the job again.
    pub fn is_restart(&self, message: MessageId) -> bool {
        self.restarts.contains(&message)
    }

    /// The user spoke to the job, so rie's own count begins again.
    pub(crate) fn afresh(&mut self) {
        *self = Self {
            round: self.round,
            nudges: std::mem::take(&mut self.nudges),
            restarts: std::mem::take(&mut self.restarts),
            ..Self::default()
        };
    }
}

/// Why a turn broke off and what helps against it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Halt {
    /// One plain sentence for the user.
    pub why: String,
    pub cure: Cure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cure {
    /// Find out from the job's record what was in the way, and go on.
    Look,
    /// The record shows nothing: something outside has to come back first, such as the
    /// usage or the sign-in.
    Later,
    /// The session is lost, but a new one can be told everything again.
    Afresh,
    /// It would break off the same way every time until the user changes something.
    User,
}

impl Halt {
    pub fn new(cure: Cure, why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            cure,
        }
    }
}

impl<T: Into<String>> From<T> for Halt {
    fn from(why: T) -> Self {
        Self::new(Cure::Look, why)
    }
}

/// The goal rie is working towards and the steps it divided it into.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub goal: String,
    pub steps: Vec<PlanStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub title: String,
    pub status: StepStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Waiting,
    Working,
    Done,
    Failed,
}

impl StepStatus {
    pub const ALL: [StepStatus; 4] = [
        StepStatus::Waiting,
        StepStatus::Working,
        StepStatus::Done,
        StepStatus::Failed,
    ];
}

/// What one reply does to the plan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanChange {
    #[default]
    Keep,
    Clear,
    /// The whole plan as it is from now on.
    Set(Plan),
}

fn name_of(project: &Path) -> String {
    project
        .file_name()
        .unwrap_or(project.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// What one job taught about handing out work in its project. At most one for each job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
    /// The job it comes from, which may be cleared by now.
    pub job: JobId,
    pub project: PathBuf,
    /// The kind of work it applies to.
    pub cue: String,
    /// What to ask for from the start.
    pub lesson: String,
    /// The words of a follow-up it rests on.
    pub evidence: String,
}

impl Lesson {
    pub fn project_name(&self) -> String {
        name_of(&self.project)
    }
}

/// The looks of the state mark in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Working,
    Waiting,
    Finished,
}

impl Job {
    pub fn mark(&self) -> Mark {
        match self.phase {
            Phase::Working if !self.asks.is_empty() => Mark::Waiting,
            Phase::Working | Phase::Checking => Mark::Working,
            Phase::Done | Phase::Stopped | Phase::Failed => Mark::Finished,
        }
    }

    pub fn project_name(&self) -> String {
        name_of(&self.project)
    }

    /// Whether it is still on its way to its end. It can be stopped then, and not cleared.
    pub fn goes_on(&self) -> bool {
        matches!(self.phase, Phase::Working | Phase::Checking)
    }

    /// What the job was told for the user, oldest first. The first one is the request.
    pub fn told(&self) -> impl DoubleEndedIterator<Item = &Message> {
        self.log
            .iter()
            .filter(|m| m.from == Speaker::Rie && !self.care.is_nudge(m.id))
    }

    /// What had to be said to the job after its first request, by the user or by rie after
    /// looking at the work, oldest first.
    pub fn corrections(&self) -> impl Iterator<Item = &Message> {
        self.log
            .iter()
            .filter(|m| m.from == Speaker::Rie && !self.care.is_restart(m.id))
            .skip(1)
    }

    /// The words for a working agent between two steps.
    pub const THINKING: &str = "생각하는 중";
    pub const CHECKING: &str = "다 됐는지 살펴보는 중";
    pub const WAITING: &str = "다시 해 보려고 기다리는 중";

    /// The words for a job in which no step goes on.
    pub fn between_steps(&self) -> &'static str {
        match self.phase {
            Phase::Checking if self.care.waits => Self::WAITING,
            Phase::Checking => Self::CHECKING,
            _ => Self::THINKING,
        }
    }

    /// What `work` is about, with a file inside the job's folder named from there.
    pub fn about<'a>(&self, work: &'a Work) -> &'a str {
        let folders = [self.workdir.as_ref(), Some(&self.project)];
        folders
            .into_iter()
            .flatten()
            .filter_map(|folder| {
                let rest = work.what.strip_prefix(folder.to_str()?)?;
                rest.strip_prefix(std::path::is_separator)
            })
            .find(|rest| !rest.is_empty())
            .unwrap_or(&work.what)
    }

    /// The line under the title: what a working agent is doing or did last, and otherwise
    /// the last thing it said or asked.
    pub fn preview(&self) -> Cow<'_, str> {
        if self.phase == Phase::Checking {
            return self.between_steps().into();
        }
        if self.mark() == Mark::Working {
            let line = |words, work| format!("{words} {}", self.about(work)).into();
            if let Some(step) = self.doing.first() {
                return line(step.work.deed.going_on(), &step.work);
            }
            match self.log.last() {
                Some(Message {
                    body: Body::Did(work),
                    ..
                }) => return line(work.deed.over(), work),
                // What it said last was about something else.
                Some(message) if message.from == Speaker::Rie => return Self::THINKING.into(),
                _ => {}
            }
        }
        self.last_words().into()
    }

    fn last_words(&self) -> &str {
        self.log
            .iter()
            .rev()
            .filter(|m| matches!(m.from, Speaker::Agent(_)))
            .find_map(|m| match &m.body {
                Body::Text(t) => Some(t.lines().next().unwrap_or("")),
                Body::Ask { approval, .. } => {
                    Some(approval.reason.as_deref().unwrap_or(&approval.detail))
                }
                Body::Change(_) | Body::Did(_) => None,
            })
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Room {
    #[default]
    Rie,
    Job(JobId),
    Settings,
}

/// Something to pick from a list, by the id its maker gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub id: String,
    pub name: String,
}

/// What the user picked. The names are kept for when a thing is not there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    /// `None` follows the microphone the system is set to.
    pub microphone: Option<Pick>,
    /// `None` takes the first voice of the account.
    pub voice: Option<Pick>,
}

/// The microphones connected now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Microphones {
    /// The name of the one the system is set to.
    pub usual: Option<String>,
    pub all: Vec<Pick>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub pick: Pick,
    /// Where a recording of it can be fetched.
    pub sample: Option<String>,
}

/// The voices of the ElevenLabs account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Voices {
    #[default]
    Asking,
    Listed(Vec<Voice>),
    Failed(String),
}

/// The microphone. Recording happens only in `Held`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mic {
    #[default]
    Off,
    /// The button is down; `heard` is the transcript so far.
    Held {
        heard: String,
        could_answer: Vec<(JobId, ApprovalId)>,
    },
    /// The button is up; the last words are still being turned into text.
    Finishing {
        heard: String,
        could_answer: Vec<(JobId, ApprovalId)>,
    },
}

/// One thing the user said, with the approvals they could have known about when they
/// began. Only those can be answered by it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub said: String,
    pub could_answer: Vec<(JobId, ApprovalId)>,
}

/// Something that happened in a job and that rie decides about without being asked. It is not a
/// [`Turn`]: nobody spoke, so nothing in it can ever allow a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub job: JobId,
    pub what: Happening,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Happening {
    /// The agent's turn with this number ended, in order or not.
    Ended { round: u64 },
    /// A tool handed this request to a person.
    Asked(ApprovalId),
}

/// The reply being read aloud and how many of its words have been spoken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Speaking {
    pub message: MessageId,
    pub words: usize,
}

/// What an agent session reports, in one form for all three tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentEvent {
    /// `session` is missing until the tool has opened one; the folder is known before that.
    Started {
        session: Option<String>,
        workdir: PathBuf,
    },
    Said(String),
    Changed(FileChange),
    /// A step began, or more is known about the one with this id.
    Began(String, Work),
    /// The step with this id is over, and whether it worked.
    Over(String, bool),
    Asked(Approval),
    /// The agent withdrew a request before it was answered.
    AskGone(ApprovalId),
    /// The agent ended its turn. Whether the job is complete is another question.
    Finished,
    Failed(Halt),
}

/// What the brain decided about one turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub say: String,
    #[serde(default)]
    pub plan: PlanChange,
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// What the brain decided about one piece of [`News`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub stands: Stand,
    pub reply: Reply,
}

/// How the goal the news belongs to stands after the decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stand {
    /// An agent works on it, so the user is not disturbed.
    GoingOn,
    Done,
    /// Only the user can settle what comes next.
    NeedsUser,
}

impl Stand {
    pub const ALL: [Stand; 3] = [Stand::GoingOn, Stand::Done, Stand::NeedsUser];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    Start {
        agent: Agent,
        project: PathBuf,
        title: String,
        prompt: String,
        /// The ended job to take over from, with what is not committed in its folder.
        #[serde(default)]
        after: Option<JobId>,
    },
    Tell {
        job: JobId,
        text: String,
    },
    Answer {
        job: JobId,
        allow: bool,
    },
    Stop {
        job: JobId,
    },
    Clear {
        job: JobId,
    },
    /// Drop the lesson that came from the job with this id.
    Forget {
        lesson: JobId,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub jobs: Vec<Job>,
    pub talk: Vec<Message>,
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    pub tuning: crate::Tuning,
    /// Oldest first.
    #[serde(default)]
    pub lessons: Vec<Lesson>,
    #[serde(default)]
    pub plan: Option<Plan>,
    /// How often rie acted on its own since the user last said something.
    #[serde(default)]
    pub(crate) alone: usize,
    #[serde(skip)]
    pub microphones: Microphones,
    #[serde(skip)]
    pub voices: Voices,
    /// The id of the voice whose sample is playing.
    #[serde(skip)]
    pub sampling: Option<String>,
    /// The id of the voice whose sample did not play, and why.
    #[serde(skip)]
    pub sample_trouble: Option<(String, String)>,
    #[serde(skip)]
    pub room: Room,
    #[serde(skip)]
    pub mic: Mic,
    /// How loud the microphone was lately, 0 to 255, newest last. At most [`Self::LOUDNESS`].
    #[serde(skip)]
    pub loudness: std::collections::VecDeque<u8>,
    #[serde(skip)]
    pub speaking: Option<Speaking>,
    /// How loud rie is at this moment, 0 to 255.
    #[serde(skip)]
    pub voice_loudness: u8,
    /// Turns waiting for the brain. The first one is being thought about.
    #[serde(skip)]
    pub turns: std::collections::VecDeque<Turn>,
    /// What rie has yet to decide about by itself. It waits until every turn is answered.
    #[serde(skip)]
    pub(crate) news: std::collections::VecDeque<News>,
    /// The number of the run that thinks about the first of the `news`.
    #[serde(skip)]
    pub(crate) weighing: Option<u64>,
    /// Why the last reply stayed silent, if it did.
    #[serde(skip)]
    pub(crate) speech_trouble: Option<String>,
    /// The last follow-up of each job that was already looked at for a lesson.
    #[serde(skip)]
    pub(crate) reflected: std::collections::HashMap<JobId, MessageId>,
    pub(crate) next_id: u64,
}

impl State {
    /// How many moments of loudness are kept.
    pub const LOUDNESS: usize = 15;

    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn jobs_of(&self, agent: Agent) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(move |j| j.agent == agent)
    }

    pub fn is_pending(&self, job: JobId, approval: &ApprovalId) -> bool {
        self.job(job)
            .is_some_and(|j| j.asks.iter().any(|a| &a.id == approval))
    }

    pub fn thinking(&self) -> bool {
        !self.turns.is_empty()
    }

    /// Sessions do not outlive the app, so work that was running when it closed is cut off.
    /// [`crate::Input::Woke`] sends it on, unless the user turned that off.
    pub fn after_restart(mut self) -> Self {
        let carries = self.carries();
        for job in self.jobs.iter_mut().filter(|job| job.goes_on()) {
            job.asks.clear();
            job.phase = if carries {
                Phase::Checking
            } else {
                Phase::Stopped
            };
        }
        self
    }

    /// Whether rie brings jobs to their end by itself.
    pub fn carries(&self) -> bool {
        self.most_alone() > 0
    }

    /// How often rie may still act on its own before it has to ask the user.
    pub fn left_alone(&self) -> usize {
        self.most_alone().saturating_sub(self.alone)
    }

    pub(crate) fn most_alone(&self) -> usize {
        // "off" is no number, and must not read as no limit.
        self.tuning.number(crate::Knob::Autonomy).unwrap_or(0)
    }
}

/// Where the parts that touch the outside world send what happened. Called from any thread.
pub type Report = std::sync::Arc<dyn Fn(crate::Input) + Send + Sync>;
