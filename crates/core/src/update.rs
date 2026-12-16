use std::path::{Path, PathBuf};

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
    /// What the brain decided in the run with this number, or why it could not.
    Weighed {
        run: u64,
        decision: Result<Decision, String>,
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
    /// Decide what follows from something that happened in a job, without a word from the user.
    Weigh {
        run: u64,
        news: News,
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
        after: Option<Base>,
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
            // The number of a run that was called off for the user's words fits no more.
            Input::Weighed { run, decision } if self.weighing == Some(run) => {
                self.weighing = None;
                if let Some(news) = self.news.pop_front() {
                    self.follow(&news, decision, now, &mut out);
                }
            }
            Input::Weighed { .. } => {}
            Input::Due { job, round } => {
                if self.is_checking(job, round) {
                    self.try_again(job, now, &mut out);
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
        self.weigh_next(&mut out);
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
        self.alone = 0;
        // The user goes first. What was being weighed is weighed again with what they said.
        self.weighing = None;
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

    /// Called after every input, so that a run thinks about the first piece of news whenever the
    /// user is not waiting for an answer. One at a time, as each decision can change the plan the
    /// next one rests on.
    fn weigh_next(&mut self, out: &mut Vec<Effect>) {
        if !self.turns.is_empty() {
            return;
        }
        while let Some(news) = self.news.front() {
            if self.is_current(news) {
                if self.weighing.is_none() {
                    let news = news.clone();
                    let run = self.fresh();
                    self.weighing = Some(run);
                    out.push(Effect::Weigh { run, news });
                }
                return;
            }
            self.news.pop_front();
            self.weighing = None;
        }
    }

    /// Whether there is still something to decide: the user or the agent can be faster.
    fn is_current(&self, news: &News) -> bool {
        match &news.what {
            Happening::Ended { round } => {
                self.is_checking(news.job, *round)
                    && self.job(news.job).is_some_and(|job| !job.care.waits)
            }
            Happening::Asked(approval) => self.is_pending(news.job, approval),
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
                    after,
                } => {
                    let order = Order {
                        agent,
                        project,
                        title,
                        prompt,
                        after,
                    };
                    self.start(order, now, out)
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
        if refused.is_none() {
            self.change_plan(reply.plan);
        }
        // The brain worded its reply as if everything worked, so a refusal replaces it.
        self.rie_says(refused.map_or(reply.say, str::to_owned), now, out);
    }

    fn change_plan(&mut self, change: PlanChange) {
        match change {
            PlanChange::Keep => {}
            PlanChange::Clear => self.plan = None,
            PlanChange::Set(plan) => self.plan = Some(plan),
        }
    }

    fn start(
        &mut self,
        order: Order,
        now: &str,
        out: &mut Vec<Effect>,
    ) -> Result<(), &'static str> {
        let Order {
            agent,
            project,
            title,
            prompt,
            after,
        } = order;
        let after = match after {
            Some(after) => Some(self.hand_over(after, &project, out)?),
            None => None,
        };
        let id = JobId(self.fresh());
        self.jobs.push(Job {
            id,
            agent,
            title: title.clone(),
            project: project.clone(),
            workdir: None,
            session: None,
            phase: Phase::Working,
            after: after.clone(),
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
            after,
        });
        Ok(())
    }

    /// Lets another job begin from the folder of `id`, which is over with that: nobody sends it
    /// on while the new one does its work.
    fn hand_over(
        &mut self,
        id: JobId,
        project: &Path,
        out: &mut Vec<Effect>,
    ) -> Result<Base, &'static str> {
        let job = self.job(id).ok_or("그 일을 찾지 못했어요.")?;
        if job.project != project {
            return Err("같은 프로젝트의 일만 이어받을 수 있어요.");
        }
        if job.phase == Phase::Working {
            return Err("아직 일하고 있어서 이어받지 못했어요.");
        }
        let folder = job
            .workdir
            .clone()
            .ok_or("작업 폴더를 만들지 못한 일이라 이어받을 것이 없어요.")?;
        if job.phase == Phase::Checking {
            self.settle(id, job.care.halt.is_none(), out);
        }
        Ok(Base { job: id, folder })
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
        // Its folder goes with it, and a job that takes over from it may still be copying that.
        let is_needed = |j: &Job| {
            j.workdir.is_none() && j.goes_on() && j.after.as_ref().is_some_and(|b| b.job == id)
        };
        if self.jobs.iter().any(is_needed) {
            return false;
        }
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
                // The buttons are there at once. rie speaks of it after looking whether the
                // request fits the goal at all.
                let message = self.talk_push(Speaker::Rie, ask, now);
                if self.left_alone() > 0 {
                    let what = Happening::Asked(approval.id);
                    self.news.push_back(News { job: id, what });
                } else {
                    let text = ask_line(agent, &title, &approval);
                    out.push(Effect::Speak { message, text });
                }
            }
            AgentEvent::AskGone(approval) => job.asks.retain(|a| a.id != approval),
            AgentEvent::Finished => self.turn_over(id, None, now, out),
            AgentEvent::Failed(halt) => self.turn_over(id, Some(halt), now, out),
        }
        out.push(Effect::Save);
    }

    /// The end of a turn is not the end of the job, and the end of a job not that of the goal:
    /// rie looks at the result and decides what comes next.
    fn turn_over(&mut self, id: JobId, halt: Option<Halt>, now: &str, out: &mut Vec<Effect>) {
        let carries = self.carries();
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let (agent, title) = (job.agent, job.title.clone());
        let care = &mut job.care;
        care.round += 1;
        care.halt = halt.clone();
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
        let known = halt
            .as_ref()
            .is_some_and(|h| care.told.as_ref() == Some(&h.why));
        if let Some(halt) = &halt
            && !known
        {
            let why = Body::Text(halt.why.clone());
            self.log_push(id, Speaker::Agent(agent), why, now);
        }
        // Even then the end of a job is looked at, as the user is owed an account of it.
        if let Some(Halt { why, .. }) = &halt
            && !carries
        {
            let say = format!("{title} 일이 멈췄어요. {why} {AT_YOUR_WORD}");
            return self.give_up(id, say, now, out);
        }
        self.check(id);
        let left = self.left_alone() > 0;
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
            // The first time rie can still give it to another agent.
            Some(Halt {
                why,
                cure: Cure::Later,
            }) if known || !left => self.wait_for_outside(id, why, now, out),
            Some(Halt {
                why,
                cure: Cure::Afresh,
            }) if !stuck && left => {
                let next = "지금까지 부탁한 말을 모두 모아 새 대화에서 이어서 하게 했어요.";
                self.rie_writes(format!("{title} 일이 멈췄어요. {why} {next}"), now, out);
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                    job.session = None;
                }
                self.alone += 1;
                self.go_on(id, None, now, out);
            }
            _ => self.news.push_back(News {
                job: id,
                what: Happening::Ended { round },
            }),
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

    /// Does what the brain decided about `news`.
    fn follow(
        &mut self,
        news: &News,
        decision: Result<Decision, String>,
        now: &str,
        out: &mut Vec<Effect>,
    ) {
        if !self.is_current(news) {
            return;
        }
        let Decision { stands, reply } = match decision {
            Ok(decision) if decision.reply.actions.iter().all(|a| self.may(news, a)) => decision,
            Ok(_) => return self.undecided(news, "어떻게 할지 정하지 못했어요.", now, out),
            Err(why) => return self.undecided(news, &why, now, out),
        };
        let acts = reply.actions.len();
        if acts > self.left_alone() {
            let why = self.limit_line();
            return self.stop_short(news, &why, now, out);
        }
        let stuck = reply.actions.iter().find_map(|action| match action {
            Action::Tell { job, .. } => self.job(*job).filter(|job| job.care.stuck()),
            _ => None,
        });
        if let Some(job) = stuck {
            let why = format!(
                "제가 {}번 이어서 하게 했는데도 나아가지 못했어요. 어떻게 할지 말해 주면 그대로 이어서 하게 할게요.",
                job.care.idle
            );
            return self.stop_short(news, &why, now, out);
        }

        self.alone += acts;
        let mut refused = None;
        for action in reply.actions {
            let done = match action {
                Action::Start {
                    agent,
                    project,
                    title,
                    prompt,
                    after,
                } => {
                    let order = Order {
                        agent,
                        project,
                        title,
                        prompt,
                        after,
                    };
                    self.start(order, now, out)
                }
                Action::Tell { job, text } => {
                    self.go_on(job, Some(text), now, out);
                    Ok(())
                }
                Action::Answer { job, .. } => {
                    if let Happening::Asked(approval) = &news.what {
                        self.answer(job, approval.clone(), false, out);
                    }
                    Ok(())
                }
                Action::Stop { .. } | Action::Clear { .. } | Action::Forget { .. } => Ok(()),
            };
            refused = refused.or(done.err());
        }
        if refused.is_none() {
            self.change_plan(reply.plan);
        }

        let ended = match news.what {
            Happening::Ended { round } if self.is_checking(news.job, round) => self.job(news.job),
            _ => None,
        };
        if let Some(job) = ended {
            match job.care.halt.clone() {
                Some(Halt {
                    why,
                    cure: Cure::Later,
                }) if stands != Stand::Done => {
                    if acts > 0 {
                        self.rie_writes(reply.say, now, out);
                    }
                    return self.wait_for_outside(news.job, why, now, out);
                }
                halt => {
                    let done = match stands {
                        Stand::Done => true,
                        Stand::GoingOn => halt.is_none(),
                        Stand::NeedsUser => false,
                    };
                    self.settle(news.job, done, out);
                }
            }
        }

        let is_left = matches!(&news.what, Happening::Asked(id) if self.is_pending(news.job, id));
        // Whatever the brain says, work that stands still is never passed over in silence.
        let goes_on = self.jobs.iter().any(|j| j.goes_on() && j.asks.is_empty());
        if stands == Stand::GoingOn && goes_on && !is_left && refused.is_none() {
            self.rie_writes(reply.say, now, out);
        } else {
            self.rie_says(refused.map_or(reply.say, str::to_owned), now, out);
        }
    }

    /// What rie may do without a word from the user. A yes to a request is not among it.
    fn may(&self, news: &News, action: &Action) -> bool {
        // A job the user stopped stays stopped until they say otherwise.
        let is_free = |job: JobId| self.job(job).filter(|job| job.phase != Phase::Stopped);
        match action {
            Action::Start { project, after, .. } => after.is_none_or(|after| {
                is_free(after).is_some_and(|j| j.project == *project && j.phase != Phase::Working)
            }),
            Action::Tell { job, .. } => is_free(*job).is_some(),
            Action::Answer { job, allow } => {
                !allow && *job == news.job && matches!(news.what, Happening::Asked(_))
            }
            Action::Stop { .. } | Action::Clear { .. } | Action::Forget { .. } => false,
        }
    }

    /// Goes by what is known without the brain.
    fn undecided(&mut self, news: &News, why: &str, now: &str, out: &mut Vec<Effect>) {
        let id = news.job;
        let left = self.left_alone() > 0;
        let Some(job) = self.job(id) else {
            return;
        };
        let halt = match &news.what {
            Happening::Asked(approval) => return self.speak_request(id, approval, out),
            Happening::Ended { .. } => job.care.halt.clone(),
        };
        match halt {
            Some(Halt {
                why,
                cure: Cure::Later,
            }) => self.wait_for_outside(id, why, now, out),
            Some(_) if !left => {
                let why = self.limit_line();
                self.stop_short(news, &why, now, out);
            }
            // What broke the job off often keeps the brain from thinking too, so rie goes on
            // without it, more slowly each time.
            Some(Halt { why, .. }) => {
                let (seconds, when) = match job.care.idle {
                    0 => (60, "1분"),
                    1 => (300, "5분"),
                    _ => (900, "15분"),
                };
                let next =
                    format!("자세한 까닭은 살펴보지 못했지만, {when} 뒤에 이어서 하게 할게요.");
                self.wait(id, why, &next, seconds, now, out);
            }
            // Without the brain the agent's own words have to do, told as what they are.
            None => {
                let (name, title) = (job.agent.name(), &job.title);
                let report = match gist(job) {
                    Some(gist) => format!("마지막 보고는 이래요. {gist} "),
                    None => "따로 남긴 보고는 없어요. ".into(),
                };
                let say = format!(
                    "{name}가 {title} 일을 마쳤다고 해요. {report}{why} 그래서 다 됐는지, 남은 것이 있는지는 제가 살펴보지 못했어요."
                );
                self.settle(id, true, out);
                self.rie_says(say, now, out);
            }
        }
    }

    /// Ends what rie does on its own with an account of how far it came.
    fn stop_short(&mut self, news: &News, why: &str, now: &str, out: &mut Vec<Effect>) {
        if let Happening::Asked(approval) = &news.what {
            return self.speak_request(news.job, approval, out);
        }
        let title = self.job(news.job).map_or("", |job| &job.title);
        let progress = match &self.plan {
            Some(plan) => {
                let done = |step: &&PlanStep| step.status == StepStatus::Done;
                format!(
                    "지금까지 {}단계 가운데 {}단계를 마쳤어요. ",
                    plan.steps.len(),
                    plan.steps.iter().filter(done).count()
                )
            }
            None => String::new(),
        };
        let say = format!("{title} 일에서 멈췄어요. {progress}{why}");
        self.give_up(news.job, say, now, out);
    }

    fn limit_line(&self) -> String {
        match self.most_alone() {
            0 => AT_YOUR_WORD.into(),
            most => format!("제가 스스로 이어 갈 수 있는 {most}번을 다 썼어요. 계속할까요?"),
        }
    }

    /// Reads aloud a request whose buttons are already in the conversation.
    fn speak_request(&self, id: JobId, approval: &ApprovalId, out: &mut Vec<Effect>) {
        let Some(job) = self.job(id) else {
            return;
        };
        let asks = |m: &&Message| matches!(&m.body, Body::Ask { job, approval: a } if *job == id && a.id == *approval);
        let (Some(message), Some(approval)) = (
            self.talk.iter().rev().find(asks),
            job.asks.iter().find(|a| a.id == *approval),
        ) else {
            return;
        };
        out.push(Effect::Speak {
            message: message.id,
            text: ask_line(job.agent, &job.title, approval),
        });
    }

    /// The job is over, as far as anyone knows.
    fn settle(&mut self, id: JobId, done: bool, out: &mut Vec<Effect>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        job.care.waits = false;
        if !done {
            job.phase = Phase::Failed;
            return;
        }
        job.phase = Phase::Done;
        // A job that went well the first time has nothing to compare, and every look
        // costs a run of the brain.
        let last = job.corrections().last().map(|m| m.id);
        if let Some(last) = last
            && self.tuning.is_on(Knob::Learn)
            && self.reflected.insert(id, last) != Some(last)
        {
            out.push(Effect::Reflect(id));
        }
    }

    fn give_up(&mut self, id: JobId, say: String, now: &str, out: &mut Vec<Effect>) {
        self.settle(id, false, out);
        self.rie_says(say, now, out);
    }

    fn wait_for_outside(&mut self, id: JobId, why: String, now: &str, out: &mut Vec<Effect>) {
        let next = "10분마다 다시 해 보고, 되는 대로 이어서 하게 할게요.";
        self.wait(id, why, next, LATER, now, out);
    }

    /// The wait is over. Starting blindly after a break-off is an act of its own; asking whether
    /// something outside is back is not.
    fn try_again(&mut self, id: JobId, now: &str, out: &mut Vec<Effect>) {
        let halt = self.job(id).and_then(|job| job.care.halt.as_ref());
        if halt.is_some_and(|halt| halt.cure != Cure::Later) {
            self.alone += 1;
        }
        self.go_on(id, None, now, out);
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
        let looked = text.is_some();
        let text = text.unwrap_or_else(|| carry_on_line(job));
        job.phase = Phase::Working;
        job.care.waits = false;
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
                if looked {
                    job.care.nudges.push(message);
                } else {
                    job.care.restarts.push(message);
                }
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
            self.rie_writes(say, now, out);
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

    /// Only in the conversation: the work goes on and nobody has to do anything.
    fn rie_writes(&mut self, text: String, now: &str, out: &mut Vec<Effect>) {
        self.talk_push(Speaker::Rie, Body::Text(text), now);
        out.push(Effect::Save);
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

/// What a new job is to be.
struct Order {
    agent: Agent,
    project: PathBuf,
    title: String,
    prompt: String,
    after: Option<JobId>,
}

/// How long until something outside is tried again, such as usage that ran out.
const LATER: u64 = 600;

const AT_YOUR_WORD: &str = "이어서 하라고 말해 주면 바로 하게 할게요.";

/// What a job is told when nobody could look at why it broke off.
fn carry_on_line(job: &Job) -> String {
    let why = job.care.halt.as_ref().map_or("", |halt| &halt.why);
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

/// The first lines of the agent's last report, as far as they can be read aloud.
fn gist(job: &Job) -> Option<String> {
    const ENOUGH: usize = 200;
    let mut since_told = job.log.iter().rev().take_while(|m| m.from != Speaker::Rie);
    let report = since_told.find_map(|m| match &m.body {
        Body::Text(text) => Some(text),
        _ => None,
    })?;
    // The first paragraph that is neither a heading, a list, a table nor code.
    let is_prose = |line: &&str| {
        let marks = ["#", "- ", "* ", "+ ", "|", "```", ">", "---"];
        !line.is_empty() && !marks.iter().any(|mark| line.starts_with(mark))
    };
    let first = report.lines().map(str::trim).find(is_prose)?;
    let plain = first.replace(['`', '*'], "");
    let mut gist = String::new();
    for sentence in plain.split_inclusive(['.', '!', '?']) {
        if gist.chars().count() + sentence.chars().count() > ENOUGH {
            break;
        }
        gist.push_str(sentence);
    }
    if gist.trim().is_empty() {
        gist = plain.chars().take(ENOUGH).collect::<String>() + "…";
    }
    Some(gist.trim().to_owned())
}

/// How rie words a request, on screen and aloud.
pub fn ask_line(agent: Agent, title: &str, approval: &Approval) -> String {
    let name = agent.name();
    match &approval.reason {
        Some(reason) => format!("{title} 일에서 {name}가 허락을 기다려요. {reason}"),
        None => format!("{title} 일에서 {name}가 허락을 기다려요."),
    }
}
