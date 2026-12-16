use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rie_core::{
    Action, Agent, AgentEvent, Decision, Deed, Effect, Happening, Input, JobId, MessageId, News,
    Reply, Report, Speaking, Stand, State, Turn,
};

use crate::hands::Hands;
use crate::scenes::{self, LOGIN, ORDER, request};

/// Acts out a story: it hears set sentences, gives jobs to make-believe agents and reads
/// replies aloud in silence.
pub struct FakeHands {
    report: Report,
    speaker: Sender<(u64, MessageId, String)>,
    /// Goes up whenever everything being read aloud should stop.
    hushed: Arc<AtomicU64>,
    /// Goes up whenever a recording starts or ends.
    recording: Arc<AtomicU64>,
    heard: String,
    ordered: bool,
    login: Option<JobId>,
    asks: HashSet<JobId>,
    /// Jobs that were stopped or cleared, and say nothing more.
    silent: Arc<Mutex<HashSet<JobId>>>,
    pace: f32,
}

impl FakeHands {
    /// `pace` stretches every wait: 1 is the speed a person would see, 0 is at once.
    pub fn new(report: Report, state: &State, pace: f32) -> Self {
        let hushed = Arc::new(AtomicU64::new(0));
        let (speaker, queue) = channel::<(u64, MessageId, String)>();
        let voice = (report.clone(), hushed.clone());
        thread::spawn(move || {
            let (report, hushed) = voice;
            for (round, message, text) in queue {
                let count = text.split_whitespace().count();
                for words in 1..=count {
                    if hushed.load(Ordering::SeqCst) != round {
                        break;
                    }
                    report(Input::Spoken(Speaking { message, words }));
                    // Nothing sounds here: the mouth opens once for each word.
                    report(Input::VoiceLoudness(220));
                    wait(130, pace);
                    report(Input::VoiceLoudness(0));
                    wait(130, pace);
                }
                report(Input::SpeechEnded(message));
            }
        });
        Self {
            report,
            speaker,
            hushed,
            recording: Arc::new(AtomicU64::new(0)),
            heard: String::new(),
            ordered: false,
            login: state.jobs.iter().find(|j| j.title == LOGIN).map(|j| j.id),
            asks: HashSet::new(),
            silent: Arc::default(),
            pace,
        }
    }

    fn listen(&mut self) {
        self.heard = if !self.asks.is_empty() {
            "응, 허락해.".into()
        } else if !self.ordered {
            ORDER.into()
        } else {
            "지금 어디까지 했어?".into()
        };
        let round = self.recording.fetch_add(1, Ordering::SeqCst) + 1;
        let (report, recording) = (self.report.clone(), self.recording.clone());
        let (line, pace) = (self.heard.clone(), self.pace);
        let line_for_meter = line.clone();
        let (meter, still) = (self.report.clone(), self.recording.clone());
        thread::spawn(move || {
            // No microphone is open here: one beat for each letter of the set sentence.
            for letter in line_for_meter.chars() {
                if still.load(Ordering::SeqCst) != round {
                    return;
                }
                meter(Input::Loudness(if letter == ' ' { 20 } else { 200 }));
                wait(60, pace);
            }
        });
        thread::spawn(move || {
            for (at, _) in line.match_indices(' ').chain([(line.len(), "")]) {
                wait(230, pace);
                if recording.load(Ordering::SeqCst) != round {
                    return;
                }
                report(Input::Hearing(line[..at].to_owned()));
            }
        });
    }

    fn think(&mut self, turn: &Turn) {
        let said = turn.said.as_str();
        let says = |words: &[&str]| words.iter().any(|w| said.contains(w));
        let reply = if let Some((job, _)) = turn.could_answer.first()
            && says(&["응", "허락", "거절", "아니", "하지 마"])
        {
            let allow = !says(&["거절", "아니", "하지 마"]);
            Reply {
                say: if allow {
                    "허락했어요."
                } else {
                    "하지 말라고 했어요."
                }
                .into(),
                actions: vec![Action::Answer { job: *job, allow }],
                ..Reply::default()
            }
        } else if let Some(agent) = named(said) {
            let story = said == ORDER;
            self.ordered = true;
            Reply {
                say: format!("{}에 맡겼어요.", agent.name()),
                actions: vec![Action::Start {
                    agent,
                    project: "/Users/me/admin-web".into(),
                    title: if story {
                        "주문 목록 화면 만들기"
                    } else {
                        said
                    }
                    .into(),
                    prompt: if story {
                        "주문 목록 화면을 만들어 줘."
                    } else {
                        said
                    }
                    .into(),
                    after: None,
                }],
                ..Reply::default()
            }
        } else {
            Reply {
                say: "블로그 글꼴과 결제 오류, 주문 목록 화면을 하고 있어요.".into(),
                ..Reply::default()
            }
        };
        self.later(500, Input::Replied(reply));
    }

    /// Every job is complete when its turn ends, and every request is left to the user.
    fn weigh(&self, run: u64, news: &News) {
        let decision = Ok(match news.what {
            Happening::Ended { .. } => scenes::done(),
            Happening::Asked(_) => Decision {
                stands: Stand::NeedsUser,
                reply: Reply {
                    say: "원격 저장소의 login-fix를 덮어쓰려고 해요. 허락할까요?".into(),
                    ..Reply::default()
                },
            },
        });
        self.later(600, Input::Weighed { run, decision });
    }

    /// The job gets going, and a moment later the login job needs an answer.
    fn begin(&mut self, job: JobId) {
        let asking = self.login.take().unwrap_or(job);
        self.asks.insert(asking);
        self.tell(
            job,
            vec![
                (
                    400,
                    AgentEvent::Said("표와 검색 칸을 만들고 있어요.".into()),
                ),
                (300, scenes::began("1", Deed::Read, "src/orders.ts")),
                (900, AgentEvent::Over("1".into(), true)),
                (700, scenes::began("2", Deed::Run, "bun test")),
            ],
        );
        self.tell(asking, vec![(2000, AgentEvent::Asked(request()))]);
    }

    fn tell(&self, job: JobId, events: Vec<(u64, AgentEvent)>) {
        let (report, silent, pace) = (self.report.clone(), self.silent.clone(), self.pace);
        thread::spawn(move || {
            for (after, event) in events {
                wait(after, pace);
                if silent.lock().is_ok_and(|s| s.contains(&job)) {
                    return;
                }
                report(Input::Agent(job, event));
            }
        });
    }

    fn silence(&mut self, job: JobId) {
        self.asks.remove(&job);
        if let Ok(mut silent) = self.silent.lock() {
            silent.insert(job);
        }
    }

    fn later(&self, after: u64, input: Input) {
        let (report, pace) = (self.report.clone(), self.pace);
        thread::spawn(move || {
            wait(after, pace);
            report(input);
        });
    }
}

impl Hands for FakeHands {
    fn act(&mut self, effect: Effect, _: &State) {
        match effect {
            Effect::StartListening => self.listen(),
            Effect::FinishListening => {
                self.recording.fetch_add(1, Ordering::SeqCst);
                self.later(150, Input::Heard(self.heard.clone()));
            }
            Effect::Hush => {
                self.hushed.fetch_add(1, Ordering::SeqCst);
            }
            Effect::Speak { message, text } => {
                let round = self.hushed.load(Ordering::SeqCst);
                let _ = self.speaker.send((round, message, text));
            }
            Effect::AskBrain(turn) => self.think(&turn),
            Effect::StartJob { job, .. } => self.begin(job),
            Effect::TellJob { job, .. } => {
                if let Ok(mut silent) = self.silent.lock() {
                    silent.remove(&job);
                }
                self.tell(job, vec![(400, AgentEvent::Said("이어서 할게요.".into()))]);
            }
            Effect::AnswerJob { job, allow, .. } => {
                self.asks.remove(&job);
                let end = if allow {
                    "login-fix를 올렸어요."
                } else {
                    "login-fix를 올리지 않았어요."
                };
                self.tell(
                    job,
                    vec![
                        (1200, AgentEvent::Said(end.into())),
                        (600, AgentEvent::Finished),
                    ],
                );
            }
            Effect::StopJob(job) => self.silence(job),
            Effect::ForgetJob(job) => self.silence(job.id),
            Effect::WatchMicrophones(true) => {
                self.later(0, Input::Microphones(scenes::microphones()));
            }
            Effect::WatchMicrophones(false) => {}
            Effect::ListVoices => self.later(600, Input::Voices(scenes::voices())),
            Effect::PlaySample { voice, .. } => self.later(2500, Input::SampleEnded(voice)),
            Effect::Weigh { run, news } => self.weigh(run, &news),
            Effect::Wait {
                job,
                round,
                seconds,
            } => self.later(seconds * 1000, Input::Due { job, round }),
            Effect::Reflect(_) | Effect::Save => {}
        }
    }
}

fn named(said: &str) -> Option<Agent> {
    [
        ("안티그래비티", Agent::Antigravity),
        ("클로드", Agent::ClaudeCode),
        ("코덱스", Agent::Codex),
    ]
    .into_iter()
    .find_map(|(name, agent)| said.contains(name).then_some(agent))
}

fn wait(ms: u64, pace: f32) {
    thread::sleep(Duration::from_millis(ms).mul_f32(pace));
}
