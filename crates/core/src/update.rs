use std::path::PathBuf;

use crate::model::*;
use crate::tuning::Knob;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Open(Room),
    MicDown,
    MicUp,
    /// How loud the microphone was in the last moment, from 0 for silence to 255.
    Loudness(u8),
    /// The transcript so far, replacing the previous one.
    Hearing(String),
    /// The final transcript; empty when nothing was said.
    Heard(String),
    HearingFailed(String),
    Typed(String),
    Replied(Reply),
    BrainFailed(String),
    /// The app is up again and can send on what was cut off when it closed.
    Woke,
    /// What became of looking at a job whose turn ended, or why that failed.
    Examined {
        job: JobId,
        round: u64,
        finding: Result<Finding, String>,
    },
    /// The time [`Effect::Wait`] was for is up.
    Due {
        job: JobId,
        round: u64,
    },
    /// What a finished job taught, if anything.
    Reflected(Option<Lesson>),
    Agent(JobId, AgentEvent),
    /// A button next to a request.
    Pressed {
        job: JobId,
        approval: ApprovalId,
        allow: bool,
    },
    Stop(JobId),
    Clear(JobId),
    Spoken(Speaking),
    /// How loud the reply coming out of the speaker is now, from 0 for silence to 255.
    VoiceLoudness(u8),
    SpeechEnded(MessageId),
    /// `message` could not be read aloud.
    SpeechFailed {
        message: MessageId,
        why: String,
    },
    Microphones(Microphones),
    Voices(Vec<Voice>),
    VoicesFailed(String),
    AskVoices,
    UseMicrophone(Option<Pick>),
    UseVoice(Pick),
    Tune(Knob, &'static str),
    /// The button that plays and stops the sample of the voice with this id.
    Sample(String),
    SampleEnded(String),
    SampleFailed {
        voice: String,
        why: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    StartListening,
    /// Stop recording and turn what was recorded into text.
    FinishListening,
    /// Stop reading aloud and forget everything still queued.
    Hush,
    Speak {
        message: MessageId,
        text: String,
    },
    AskBrain(Turn),
    /// Look at a job whose turn ended: whether it is complete, what was in the way if not, and
    /// how it goes on.
    Examine {
        job: JobId,
        round: u64,
    },
    /// Report [`Input::Due`] after this many seconds.
    Wait {
        job: JobId,
        round: u64,
        seconds: u64,
    },
    /// Look for a lesson in what a finished job had to be told again.
    Reflect(JobId),
    StartJob {
        job: JobId,
        agent: Agent,
        project: PathBuf,
        title: String,
        prompt: String,
    },
    /// Say something more to a job, continuing its session if it has ended.
    TellJob {
        job: JobId,
        text: String,
    },
    AnswerJob {
        job: JobId,
        approval: ApprovalId,
        allow: bool,
    },
    StopJob(JobId),
    /// Drop the job's session and its worktree if nothing in it would be lost.
    ForgetJob(Box<Job>),
    /// Report the connected microphones now and whenever they change, or stop doing so.
    WatchMicrophones(bool),
    ListVoices,
    PlaySample {
        voice: String,
        url: String,
    },
    Save,
}

impl State {
    /// `now` is the local time as `HH:MM`.
    pub fn update(&mut self, input: Input, now: &str) -> Vec<Effect> {
        let mut out = Vec::new();
        match input {
            Input::Open(Room::Job(id)) if self.job(id).is_none() => {}
            Input::Open(room) => {
                let before = std::mem::replace(&mut self.room, room);
                if before == room {
                    return out;
                }
                // The button is gone from under the finger.
                self.let_go(&mut out);
                if room == Room::Settings {
                    out.push(Effect::WatchMicrophones(true));
                    self.ask_voices(&mut out);
                } else if before == Room::Settings {
                    out.push(Effect::WatchMicrophones(false));
                    self.stop_sample(&mut out);
                }
            }

            Input::MicDown => {
                if self.mic == Mic::Off {
                    self.mic = Mic::Held {
                        heard: String::new(),
                        could_answer: self.pending(),
                    };
                    self.hush();
                    self.sampling = None;
                    self.loudness.clear();
                    out.extend([Effect::Hush, Effect::StartListening]);
                }
            }
            Input::MicUp => self.let_go(&mut out),
            Input::Loudness(loudness) => {
                if matches!(self.mic, Mic::Held { .. }) {
                    if self.loudness.len() == Self::LOUDNESS {
                        self.loudness.pop_front();
                    }
                    self.loudness.push_back(loudness);
                }
            }
            Input::Hearing(text) => {
                if let Mic::Held { heard, .. } | Mic::Finishing { heard, .. } = &mut self.mic {
                    *heard = text;
                }
            }
            Input::Heard(text) => {
                if let Mic::Held { could_answer, .. } | Mic::Finishing { could_answer, .. } =
                    std::mem::take(&mut self.mic)
                {
                    self.take_turn(text, could_answer, now, &mut out);
                }
            }
            Input::HearingFailed(why) => {
                self.mic = Mic::Off;
                self.rie_says(why, now, &mut out);
            }
            Input::Typed(text) => {
                let could_answer = self.pending();
                self.take_turn(text, could_answer, now, &mut out);
            }

            Input::Replied(reply) => {
                if let Some(turn) = self.turns.pop_front() {
                    self.obey(reply, &turn, now, &mut out);
                    self.think_next(&mut out);
                }
            }
            Input::BrainFailed(why) => {
                if self.turns.pop_front().is_some() {
                    self.rie_says(why, now, &mut out);
                    self.think_next(&mut out);
                }
            }

            Input::Woke => self.wake(now, &mut out),
            Input::Examined {
                job,
                round,
                finding,
            } => {
                if self.is_checking(job, round) {
                    self.follow(job, finding, now, &mut out);
                }
            }
            Input::Due { job, round } => {
                if self.is_checking(job, round) {
                    self.go_on(job, None, now, &mut out);
                }
            }

            Input::Reflected(Some(lesson)) if self.tuning.is_on(Knob::Learn) => {
                // Written only: it comes on its own, at any moment.
                let told = format!(
                    "{} 일에서 배웠어요. {}, {}",
                    lesson.project_name(),
                    lesson.cue,
                    lesson.lesson
                );
                self.lessons.retain(|known| known.job != lesson.job);
                self.lessons.push(lesson);
                self.talk_push(Speaker::Rie, Body::Text(told), now);
                out.push(Effect::Save);
            }
            Input::Reflected(_) => {}

            Input::Agent(id, event) => self.agent_reports(id, event, now, &mut out),

            Input::Pressed {
                job,
                approval,
                allow,
            } => {
                if self.is_pending(job, &approval) {
                    let word = if allow { "허락" } else { "거절" };
                    self.talk_push(Speaker::User, Body::Text(word.into()), now);
                    let name = self.job(job).map_or("", |j| j.agent.name());
                    let text = if allow {
                        format!("{name}에 허락했어요.")
                    } else {
                        format!("{name}에 하지 말라고 했어요.")
                    };
                    self.answer(job, approval, allow, &mut out);
                    self.rie_says(text, now, &mut out);
                }
            }
            Input::Stop(id) => self.stop(id, now, &mut out),
            Input::Clear(id) => {
                self.clear(id, &mut out);
            }

            Input::Spoken(speaking) => {
                if self.mic == Mic::Off {
                    self.speaking = Some(speaking);
                }
            }
            Input::VoiceLoudness(loudness) => {
                if self.speaking.is_some() {
                    self.voice_loudness = loudness;
                }
            }
            Input::SpeechFailed { message, why } => {
                if self.speaking.is_some_and(|s| s.message == message) {
                    self.hush();
                }
                // Written only: reading it aloud would fail the same way. Said once until
                // something else fails or works, as every reply would repeat it.
                if self.speech_trouble.as_ref() != Some(&why) {
                    self.talk_push(Speaker::Rie, Body::Text(why.clone()), now);
                    self.speech_trouble = Some(why);
                    out.push(Effect::Save);
                }
            }
            Input::SpeechEnded(id) => {
                self.speech_trouble = None;
                if self.speaking.is_some_and(|s| s.message == id) {
                    self.hush();
                }
            }

            Input::Microphones(microphones) => self.microphones = microphones,
            Input::Voices(voices) => self.voices = Voices::Listed(voices),
            Input::VoicesFailed(why) => self.voices = Voices::Failed(why),
            Input::AskVoices => self.ask_voices(&mut out),
            Input::UseMicrophone(microphone) => {
                self.choices.microphone = microphone;
                out.push(Effect::Save);
            }
            Input::UseVoice(voice) => {
                self.choices.voice = Some(voice);
                out.push(Effect::Save);
            }
            Input::Tune(knob, value) => {
                self.tuning.set(knob, value);
                out.push(Effect::Save);
            }
            Input::Sample(voice) => {
                let playing = self.sampling.as_ref() == Some(&voice);
                let url = match &self.voices {
                    Voices::Listed(all) if !playing => all
                        .iter()
                        .find(|v| v.pick.id == voice)
                        .and_then(|v| v.sample.clone()),
                    _ => None,
                };
                self.stop_sample(&mut out);
                if let Some(url) = url {
                    self.hush();
                    self.sampling = Some(voice.clone());
                    out.extend([Effect::Hush, Effect::PlaySample { voice, url }]);
                }
            }
            Input::SampleEnded(voice) => {
                if self.sampling.as_ref() == Some(&voice) {
                    self.sampling = None;
                }
            }
            Input::SampleFailed { voice, why } => {
                if self.sampling.as_ref() == Some(&voice) {
                    self.sampling = None;
                    self.sample_trouble = Some((voice, why));
                }
            }
        }
        out
    }

    fn hush(&mut self) {
        self.speaking = None;
        self.voice_loudness = 0;
    }

    fn let_go(&mut self, out: &mut Vec<Effect>) {
        self.mic = match std::mem::take(&mut self.mic) {
            Mic::Held {
                heard,
                could_answer,
            } => {
                out.push(Effect::FinishListening);
                Mic::Finishing {
                    heard,
                    could_answer,
                }
            }
            other => other,
        };
    }

    /// A list that is already there stays until the new one comes.
    fn ask_voices(&mut self, out: &mut Vec<Effect>) {
        if !matches!(self.voices, Voices::Listed(_)) {
            self.voices = Voices::Asking;
        }
        out.push(Effect::ListVoices);
    }

    fn stop_sample(&mut self, out: &mut Vec<Effect>) {
        self.sample_trouble = None;
        if self.sampling.take().is_some() {
            out.push(Effect::Hush);
        }
    }

    fn pending(&self) -> Vec<(JobId, ApprovalId)> {
        self.jobs
            .iter()
            .flat_map(|j| j.asks.iter().map(|a| (j.id, a.id.clone())))
            .collect()
    }

    fn take_turn(
        &mut self,
        text: String,
        could_answer: Vec<(JobId, ApprovalId)>,
        now: &str,
        out: &mut Vec<Effect>,
    ) {
        let said = text.trim().to_owned();
        if said.is_empty() {
            return;
        }
        self.talk_push(Speaker::User, Body::Text(said.clone()), now);
        self.turns.push_back(Turn { said, could_answer });
        if self.turns.len() == 1 {
            self.think_next(out);
        }
        out.push(Effect::Save);
    }

    fn think_next(&self, out: &mut Vec<Effect>) {
        if let Some(turn) = self.turns.front() {
            out.push(Effect::AskBrain(turn.clone()));
        }
    }

    fn obey(&mut self, reply: Reply, turn: &Turn, now: &str, out: &mut Vec<Effect>) {
        let mut refused = None;
        for action in reply.actions {
            let done = match action {
                Action::Start {
                    agent,
                    project,
                    title,
                    prompt,
                } => {
                    self.start(agent, project, title, prompt, now, out);
                    Ok(())
                }
                Action::Tell { job, text } => self.tell(job, text, now, out),
                Action::Answer { job, allow } => {
                    let known = self.job(job).and_then(|j| {
                        j.asks
                            .iter()
                            .find(|a| {
                                turn.could_answer
                                    .iter()
                                    .any(|(on, id)| *on == job && *id == a.id)
                            })
                            .map(|a| a.id.clone())
                    });
                    match known {
                        Some(approval) => {
                            self.answer(job, approval, allow, out);
                            Ok(())
                        }
                        None => Err("지금 답할 수 있는 요청이 없어요."),
                    }
                }
                Action::Stop { job } if self.job(job).is_some() => {
                    self.stop(job, now, out);
                    Ok(())
                }
                Action::Clear { job } => {
                    if self.clear(job, out) {
                        Ok(())
                    } else {
                        Err("아직 일하고 있어서 치우지 못했어요.")
                    }
                }
                Action::Stop { .. } => Err("그 일을 찾지 못했어요."),
                Action::Forget { lesson } => {
                    let before = self.lessons.len();
                    self.lessons.retain(|known| known.job != lesson);
                    if self.lessons.len() < before {
                        Ok(())
                    } else {
                        Err("그렇게 배운 것을 찾지 못했어요.")
                    }
                }
            };
            refused = refused.or(done.err());
        }
        // The brain worded its reply as if everything worked, so a refusal replaces it.
        self.rie_says(refused.map_or(reply.say, str::to_owned), now, out);
    }

    fn start(
        &mut self,
        agent: Agent,
        project: PathBuf,
        title: String,
        prompt: String,
        now: &str,
        out: &mut Vec<Effect>,
    ) {
        let id = JobId(self.fresh());
        self.jobs.push(Job {
            id,
            agent,
            title: title.clone(),
            project: project.clone(),
            workdir: None,
            session: None,
            phase: Phase::Working,
            asks: Vec::new(),
            log: Vec::new(),
            doing: Vec::new(),
            care: Care::default(),
        });
        self.log_push(id, Speaker::Rie, Body::Text(prompt.clone()), now);
        out.push(Effect::StartJob {
            job: id,
            agent,
            project,
            title,
            prompt,
        });
    }

    fn tell(
        &mut self,
        id: JobId,
        text: String,
        now: &str,
        out: &mut Vec<Effect>,
    ) -> Result<(), &'static str> {
        let job = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or("그 일을 찾지 못했어요.")?;
        job.phase = Phase::Working;
        job.care.afresh();
        self.log_push(id, Speaker::Rie, Body::Text(text.clone()), now);
        out.push(Effect::TellJob { job: id, text });
        Ok(())
    }

    fn answer(&mut self, id: JobId, approval: ApprovalId, allow: bool, out: &mut Vec<Effect>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.asks.retain(|a| a.id != approval);
            out.extend([
                Effect::AnswerJob {
                    job: id,
                    approval,
                    allow,
                },
                Effect::Save,
            ]);
        }
    }

    fn stop(&mut self, id: JobId, now: &str, out: &mut Vec<Effect>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id && j.goes_on()) {
            job.phase = Phase::Stopped;
            job.asks.clear();
            self.all_over(id, now);
            out.extend([Effect::StopJob(id), Effect::Save]);
        }
    }

    fn clear(&mut self, id: JobId, out: &mut Vec<Effect>) -> bool {
        let Some(at) = self.jobs.iter().position(|j| j.id == id && !j.goes_on()) else {
            return false;
        };
        let job = self.jobs.remove(at);
        if self.room == Room::Job(id) {
            self.room = Room::Rie;
        }
        out.extend([Effect::ForgetJob(Box::new(job)), Effect::Save]);
        true
    }

    fn agent_reports(&mut self, id: JobId, event: AgentEvent, now: &str, out: &mut Vec<Effect>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        if let AgentEvent::Started { session, workdir } = event {
            job.session = session.or(job.session.take());
            job.workdir = Some(workdir);
            out.push(Effect::Save);
            return;
        }
        // Told more just as its turn ended, a job can be at work again although the news of the
        // old end came last.
        let at_work = matches!(
            event,
            AgentEvent::Said(_)
                | AgentEvent::Changed(_)
                | AgentEvent::Began(..)
                | AgentEvent::Asked(_)
        );
        if matches!(job.phase, Phase::Done | Phase::Checking) && at_work {
            job.phase = Phase::Working;
        }
        // A stopped job can still send what it was in the middle of.
        if job.phase != Phase::Working {
            return;
        }
        let (agent, title) = (job.agent, job.title.clone());
        let from = Speaker::Agent(agent);
        if matches!(event, AgentEvent::Finished | AgentEvent::Failed(_)) {
            job.asks.clear();
            self.all_over(id, now);
        }
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        match event {
            AgentEvent::Started { .. } => {}
            AgentEvent::Began(step, work) => {
                match job.doing.iter_mut().find(|known| known.id == step) {
                    Some(known) => known.work = work,
                    None => job.doing.push(Step {
                        id: step,
                        work,
                        since: now.into(),
                    }),
                }
                // What goes on now is not kept.
                return;
            }
            AgentEvent::Over(step, worked) => {
                job.care.moved |= worked;
                let Some(at) = job.doing.iter().position(|known| known.id == step) else {
                    return;
                };
                let Step { work, .. } = job.doing.remove(at);
                self.did(id, work, now);
            }
            AgentEvent::Said(text) => {
                self.log_push(id, from, Body::Text(text), now);
            }
            AgentEvent::Changed(change) => {
                job.care.moved = true;
                self.log_push(id, from, Body::Change(change), now);
            }
            AgentEvent::Asked(approval) => {
                job.asks.push(approval.clone());
                let ask = Body::Ask {
                    job: id,
                    approval: approval.clone(),
                };
                self.log_push(id, from, ask.clone(), now);
                let message = self.talk_push(Speaker::Rie, ask, now);
                out.push(Effect::Speak {
                    message,
                    text: ask_line(agent, &title, &approval),
                });
            }
            AgentEvent::AskGone(approval) => job.asks.retain(|a| a.id != approval),
            AgentEvent::Finished => self.turn_over(id, None, now, out),
            AgentEvent::Failed(halt) => self.turn_over(id, Some(halt), now, out),
        }
        out.push(Effect::Save);
    }

    /// The end of a turn is not the end of the job: unless the user turned it off, rie finds out
    /// whether the job is complete and sends it on until it is.
    fn turn_over(&mut self, id: JobId, halt: Option<Halt>, now: &str, out: &mut Vec<Effect>) {
        let carries = self.carries();
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let (agent, title) = (job.agent, job.title.clone());
        let care = &mut job.care;
        care.round += 1;
        care.halt = halt.as_ref().map(|halt| halt.why.clone());
        let cure = halt.as_ref().map(|halt| halt.cure);
        if std::mem::take(&mut care.moved) {
            care.idle = 0;
            care.told = None;
        } else if care.spurred && cure != Some(Cure::Later) {
            care.idle += 1;
        }
        if cure.is_none() {
            care.told = None;
        }
        let (round, stuck) = (care.round, care.stuck());
        // Trying again and again for the same reason fills neither the record nor the talk.
        let known = halt.is_some() && care.told == care.halt;
        if let Some(halt) = &halt
            && !known
        {
            let why = Body::Text(halt.why.clone());
            self.log_push(id, Speaker::Agent(agent), why, now);
        }
        if !carries {
            return match halt {
                None => self.complete(id, None, now, out),
                Some(Halt { why, .. }) => {
                    let say = format!("{title} 일이 멈췄어요. {why} {AT_YOUR_WORD}");
                    self.give_up(id, say, now, out);
                }
            };
        }
        self.check(id);
        match halt {
            Some(Halt {
                why,
                cure: Cure::User,
            }) => {
                let say = format!(
                    "{title} 일이 멈췄어요. {why} 이 문제가 풀리면 말해 주세요. 바로 이어서 하게 할게요."
                );
                self.give_up(id, say, now, out);
            }
            Some(Halt {
                why,
                cure: Cure::Later,
            }) => {
                let next = "10분마다 다시 해 보고, 되는 대로 이어서 하게 할게요.";
                self.wait(id, why, next, LATER, now, out);
            }
            Some(Halt {
                why,
                cure: Cure::Afresh,
            }) if !stuck => {
                let next = "지금까지 부탁한 말을 모두 모아 새 대화에서 이어서 하게 했어요.";
                self.rie_says(format!("{title} 일이 멈췄어요. {why} {next}"), now, out);
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                    job.session = None;
                }
                self.go_on(id, None, now, out);
            }
            _ => out.push(Effect::Examine { job: id, round }),
        }
    }

    fn is_checking(&self, id: JobId, round: u64) -> bool {
        self.job(id)
            .is_some_and(|job| job.phase == Phase::Checking && job.care.round == round)
    }

    fn check(&mut self, id: JobId) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.phase = Phase::Checking;
            job.care.waits = false;
        }
    }

    /// Does what the look at a job came to.
    fn follow(
        &mut self,
        id: JobId,
        finding: Result<Finding, String>,
        now: &str,
        out: &mut Vec<Effect>,
    ) {
        let most = self.tuning.number(Knob::Carry);
        let Some(job) = self.job(id) else {
            return;
        };
        let care = &job.care;
        let how = if care.halt.is_some() {
            "멈췄어요"
        } else {
            "아직 다 끝나지 않았어요"
        };
        let title = &job.title;
        match finding {
            Ok(Finding::Done) => self.complete(id, None, now, out),
            Ok(Finding::Ask { why, need }) => {
                let say = format!("{title} 일이 {how}. {why} {need}");
                self.give_up(id, say, now, out);
            }
            Ok(Finding::GoOn { why, .. }) if care.stuck() => {
                let say = format!(
                    "{title} 일이 {how}. {why} 제가 {}번 이어서 하게 했는데도 나아가지 못했어요. 어떻게 할지 말해 주면 그대로 이어서 하게 할게요.",
                    care.idle
                );
                self.give_up(id, say, now, out);
            }
            Ok(Finding::GoOn { why, .. }) if most.is_some_and(|most| care.tries >= most) => {
                let say = format!(
                    "{title} 일이 {how}. {why} 설정에서 정한 {}번을 모두 이어서 했어요. {AT_YOUR_WORD}",
                    care.tries
                );
                self.give_up(id, say, now, out);
            }
            Ok(Finding::GoOn { why, next, text }) => {
                let say = format!("{title} 일이 {how}. {why} {next}");
                self.rie_says(say, now, out);
                self.go_on(id, Some(text), now, out);
            }
            // What broke the job off often keeps the brain from thinking too, so rie goes on
            // without it, more slowly each time.
            Err(_) if let Some(why) = care.halt.clone() => {
                let (seconds, when) = match care.idle {
                    0 => (60, "1분"),
                    1 => (300, "5분"),
                    _ => (900, "15분"),
                };
                let next =
                    format!("자세한 까닭은 살펴보지 못했지만, {when} 뒤에 이어서 하게 할게요.");
                self.wait(id, why, &next, seconds, now, out);
            }
            Err(why) => self.complete(id, Some(why), now, out),
        }
    }

    /// `doubt` is why nobody could look whether it is true.
    fn complete(&mut self, id: JobId, doubt: Option<String>, now: &str, out: &mut Vec<Effect>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.phase = Phase::Done;
        // A job that went well the first time has nothing to compare, and every look
        // costs a run of the brain.
        let last = job.follow_ups().last().map(|m| m.id);
        let (title, name) = (&job.title, job.agent.name());
        let say = match doubt {
            None => format!("{title} 일이 끝났어요."),
            Some(why) => format!(
                "{name}가 {title} 일을 마쳤다고 해요. {why} 그래서 다 됐는지는 제가 살펴보지 못했어요. 빠진 것이 있으면 말해 주세요. 이어서 하게 할게요."
            ),
        };
        self.rie_says(say, now, out);
        if let Some(last) = last
            && self.tuning.is_on(Knob::Learn)
            && self.reflected.insert(id, last) != Some(last)
        {
            out.push(Effect::Reflect(id));
        }
    }

    fn give_up(&mut self, id: JobId, say: String, now: &str, out: &mut Vec<Effect>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.phase = Phase::Failed;
        }
        self.rie_says(say, now, out);
    }

    /// Holds the job until a set time. Said once for as long as the reason stays the same.
    fn wait(
        &mut self,
        id: JobId,
        why: String,
        next: &str,
        seconds: u64,
        now: &str,
        out: &mut Vec<Effect>,
    ) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.care.waits = true;
        let round = job.care.round;
        if job.care.told.as_ref() != Some(&why) {
            let say = format!("{} 일이 멈췄어요. {why} {next}", job.title);
            job.care.told = Some(why);
            self.rie_says(say, now, out);
        }
        out.push(Effect::Wait {
            job: id,
            round,
            seconds,
        });
    }

    /// Sends the job on with `text`, or with words that fit any job when nobody could look.
    fn go_on(&mut self, id: JobId, text: Option<String>, now: &str, out: &mut Vec<Effect>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let text = text.unwrap_or_else(|| carry_on_line(job));
        job.phase = Phase::Working;
        // Time that passed while nothing could be done is not a try.
        job.care.tries += usize::from(!std::mem::take(&mut job.care.waits));
        job.care.spurred = true;
        // The same words again after a vain try are not written again.
        let again = job.care.told.is_some()
            && job
                .log
                .iter()
                .rev()
                .find(|m| m.from == Speaker::Rie)
                .is_some_and(|m| job.care.is_nudge(m.id) && m.body == Body::Text(text.clone()));
        if !again {
            let message = self.log_push(id, Speaker::Rie, Body::Text(text.clone()), now);
            if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                job.care.nudged(message);
            }
        }
        out.extend([Effect::TellJob { job: id, text }, Effect::Save]);
    }

    /// Sends on every job that was cut off when the app closed.
    fn wake(&mut self, now: &str, out: &mut Vec<Effect>) {
        let cut = |job: &&Job| job.phase == Phase::Checking;
        let cut: Vec<_> = self.jobs.iter().filter(cut).map(|job| job.id).collect();
        for id in cut {
            let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
                continue;
            };
            job.care.halt = Some("앱이 꺼지면서 하던 일이 끊겼어요.".into());
            let say = format!(
                "앱이 꺼지면서 {} 일이 끊겼어요. 멈춘 곳부터 이어서 하게 했어요.",
                job.title
            );
            self.rie_says(say, now, out);
            self.go_on(id, None, now, out);
        }
    }

    /// Nothing goes on in a job whose turn ended.
    fn all_over(&mut self, id: JobId, now: &str) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        for step in std::mem::take(&mut job.doing) {
            self.did(id, step.work, now);
        }
    }

    /// A change is reported by itself, with its lines.
    fn did(&mut self, id: JobId, work: Work, now: &str) {
        if work.deed != Deed::Edit
            && let Some(agent) = self.job(id).map(|j| j.agent)
        {
            self.log_push(id, Speaker::Agent(agent), Body::Did(work), now);
        }
    }

    fn rie_says(&mut self, text: String, now: &str, out: &mut Vec<Effect>) {
        if text.is_empty() {
            return;
        }
        let message = self.talk_push(Speaker::Rie, Body::Text(text.clone()), now);
        out.extend([Effect::Speak { message, text }, Effect::Save]);
    }

    fn talk_push(&mut self, from: Speaker, body: Body, now: &str) -> MessageId {
        let id = MessageId(self.fresh());
        self.talk.push(Message {
            id,
            from,
            time: now.into(),
            body,
        });
        id
    }

    fn log_push(&mut self, job: JobId, from: Speaker, body: Body, now: &str) -> MessageId {
        let id = MessageId(self.fresh());
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job) {
            job.log.push(Message {
                id,
                from,
                time: now.into(),
                body,
            });
        }
        id
    }

    fn fresh(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

/// How long until something outside is tried again, such as usage that ran out.
const LATER: u64 = 600;

const AT_YOUR_WORD: &str = "이어서 하라고 말해 주면 바로 하게 할게요.";

/// What a job is told when nobody could look at why it broke off.
fn carry_on_line(job: &Job) -> String {
    let why = job.care.halt.as_deref().unwrap_or_default();
    let mut text = format!(
        "일이 끝나기 전에 멈췄어요. {why} 지금 상태를 먼저 확인하고, 부탁한 일이 모두 끝날 때까지 이어서 해 주세요. \
         실행되지 않은 명령이 아직 필요하면 한 번에 하나씩 다시 해 주세요. 안전 확인은 우회하지 마세요. \
         이미 다 끝났으면 무엇을 했는지만 알려 주세요."
    );
    // The turn may have broken off before the agent took this in.
    if let Some(Message {
        body: Body::Text(last),
        ..
    }) = job.told().next_back()
    {
        text.push_str(&format!("\n\n마지막으로 부탁한 말:\n{last}"));
    }
    text
}

/// How rie words a request, on screen and aloud.
pub fn ask_line(agent: Agent, title: &str, approval: &Approval) -> String {
    let name = agent.name();
    match &approval.reason {
        Some(reason) => format!("{title} 일에서 {name}가 허락을 기다려요. {reason}"),
        None => format!("{title} 일에서 {name}가 허락을 기다려요."),
    }
}
