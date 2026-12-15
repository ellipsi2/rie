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
    ForgetJob(Job),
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
        if let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.phase == Phase::Working)
        {
            job.phase = Phase::Stopped;
            job.asks.clear();
            self.all_over(id, now);
            out.extend([Effect::StopJob(id), Effect::Save]);
        }
    }

    fn clear(&mut self, id: JobId, out: &mut Vec<Effect>) -> bool {
        let Some(at) = self
            .jobs
            .iter()
            .position(|j| j.id == id && j.phase != Phase::Working)
        else {
            return false;
        };
        let job = self.jobs.remove(at);
        if self.room == Room::Job(id) {
            self.room = Room::Rie;
        }
        out.extend([Effect::ForgetJob(job), Effect::Save]);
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
        if job.phase == Phase::Done && at_work {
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
            AgentEvent::Over(step) => {
                let Some(at) = job.doing.iter().position(|known| known.id == step) else {
                    return;
                };
                let Step { work, .. } = job.doing.remove(at);
                self.did(id, work, now);
            }
            AgentEvent::Said(text) => self.log_push(id, from, Body::Text(text), now),
            AgentEvent::Changed(change) => self.log_push(id, from, Body::Change(change), now),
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
            AgentEvent::Finished => {
                job.phase = Phase::Done;
                // A job that went well the first time has nothing to compare, and every look
                // costs a run of the brain.
                let last = job.follow_ups().last().map(|m| m.id);
                self.rie_says(format!("{title} 일이 끝났어요."), now, out);
                if let Some(last) = last
                    && self.tuning.is_on(Knob::Learn)
                    && self.reflected.insert(id, last) != Some(last)
                {
                    out.push(Effect::Reflect(id));
                }
            }
            AgentEvent::Failed(why) => {
                job.phase = Phase::Failed;
                self.log_push(id, from, Body::Text(why), now);
                self.rie_says(format!("{title} 일이 멈췄어요."), now, out);
            }
        }
        out.push(Effect::Save);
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

    fn log_push(&mut self, job: JobId, from: Speaker, body: Body, now: &str) {
        let id = MessageId(self.fresh());
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job) {
            job.log.push(Message {
                id,
                from,
                time: now.into(),
                body,
            });
        }
    }

    fn fresh(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

/// How rie words a request, on screen and aloud.
pub fn ask_line(agent: Agent, title: &str, approval: &Approval) -> String {
    let name = agent.name();
    match &approval.reason {
        Some(reason) => format!("{title} 일에서 {name}가 허락을 기다려요. {reason}"),
        None => format!("{title} 일에서 {name}가 허락을 기다려요."),
    }
}
