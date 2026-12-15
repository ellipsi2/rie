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
    /// Oldest first. Empty unless `phase` is `Working`.
    pub asks: Vec<Approval>,
    pub log: Vec<Message>,
    /// What the agent is in the middle of, oldest first. Empty unless `phase` is `Working`.
    #[serde(skip)]
    pub doing: Vec<Step>,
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
            Phase::Working if self.asks.is_empty() => Mark::Working,
            Phase::Working => Mark::Waiting,
            Phase::Done | Phase::Stopped | Phase::Failed => Mark::Finished,
        }
    }

    pub fn project_name(&self) -> String {
        name_of(&self.project)
    }

    /// What the job was told after its first request, oldest first.
    pub fn follow_ups(&self) -> impl Iterator<Item = &Message> {
        self.log.iter().filter(|m| m.from == Speaker::Rie).skip(1)
    }

    /// The words for a working agent between two steps.
    pub const THINKING: &str = "생각하는 중";

    /// What `work` is about, with a file inside the job's folder named from there.
    pub fn about<'a>(&self, work: &'a Work) -> &'a str {
        let folders = [self.workdir.as_ref(), Some(&self.project)];
        folders
            .into_iter()
            .flatten()
            .filter_map(|folder| work.what.strip_prefix(folder.to_str()?)?.strip_prefix('/'))
            .find(|rest| !rest.is_empty())
            .unwrap_or(&work.what)
    }

    /// The line under the title: what a working agent is doing or did last, and otherwise
    /// the last thing it said or asked.
    pub fn preview(&self) -> Cow<'_, str> {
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
    /// `None` follows the microphone macOS is set to.
    pub microphone: Option<Pick>,
    /// `None` takes the first voice of the account.
    pub voice: Option<Pick>,
}

/// The microphones connected now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Microphones {
    /// The name of the one macOS is set to.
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
    /// The step with this id is over, however it went.
    Over(String),
    Asked(Approval),
    /// The agent withdrew a request before it was answered.
    AskGone(ApprovalId),
    /// The turn ended and the agent has nothing left to do.
    Finished,
    Failed(String),
}

/// What the brain decided about one turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub say: String,
    #[serde(default)]
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    Start {
        agent: Agent,
        project: PathBuf,
        title: String,
        prompt: String,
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

    /// Sessions do not outlive the app, so work that was running when it closed is stopped.
    pub fn after_restart(mut self) -> Self {
        for job in &mut self.jobs {
            if job.phase == Phase::Working {
                job.phase = Phase::Stopped;
                job.asks.clear();
            }
        }
        self
    }
}

/// Where the parts that touch the outside world send what happened. Called from any thread.
pub type Report = std::sync::Arc<dyn Fn(crate::Input) + Send + Sync>;
