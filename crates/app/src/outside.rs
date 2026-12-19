use std::time::Duration;

use rie_agents::{Runner, Source};
use rie_brain::Brain;
use rie_core::{Base, Effect, Input, Knob, Report, State};
use rie_voice::Voice;

use crate::Hands;

pub struct Settings {
    pub agents: rie_agents::Config,
    pub brain: rie_brain::Config,
    pub voice: rie_voice::Config,
    pub devices: rie_voice::Parts,
}

impl Settings {
    /// The tools, the account and the devices of this computer.
    pub fn of_this_computer() -> Self {
        let agents = rie_agents::Config::find();
        Self {
            brain: rie_brain::Config {
                folder: agents.data_dir.join("brain"),
                ..rie_brain::Config::default()
            },
            agents,
            voice: rie_voice::Config::default(),
            devices: rie_voice::Parts::default(),
        }
    }
}

/// The real hands: ElevenLabs, Claude Code as the brain, and the coding agents.
pub struct Outside {
    voice: Voice,
    brain: Brain,
    runner: Runner,
    report: Report,
}

impl Outside {
    pub fn new(settings: Settings, report: Report) -> Self {
        Self {
            voice: Voice::with_parts(settings.voice, settings.devices, report.clone()),
            brain: Brain::new(settings.brain, report.clone()),
            runner: Runner::new(settings.agents, report.clone()),
            report,
        }
    }
}

impl Hands for Outside {
    fn act(&mut self, effect: Effect, state: &State) {
        let source = |after: Option<&Base>| match after {
            Some(base) => Source::Folder(base.folder.clone()),
            None => Source::Project {
                carry: state.tuning.get(Knob::Changes) == "take",
            },
        };
        match effect {
            Effect::StartListening => {
                let microphone = state.choices.microphone.as_ref();
                self.voice
                    .start_listening(microphone.map(|m| m.id.clone()), &state.tuning);
            }
            Effect::FinishListening => self.voice.finish_listening(),
            Effect::Hush => self.voice.hush(),
            Effect::Speak { message, text } => {
                let voice = state.choices.voice.as_ref().map(|v| v.id.clone());
                self.voice.speak(message, voice, text, &state.tuning);
            }
            Effect::AskBrain(turn) => self.brain.ask(turn, state, &self.runner.installed()),
            Effect::Weigh { run, news } => {
                self.brain.weigh(run, news, state, &self.runner.installed());
            }
            Effect::Wait {
                job,
                round,
                seconds,
            } => {
                let report = self.report.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(seconds));
                    report(Input::Due { job, round });
                });
            }
            Effect::Reflect(job) => {
                if let Some(job) = state.job(job) {
                    self.brain.reflect(job, state);
                }
            }
            Effect::StartJob {
                job,
                agent,
                project,
                title,
                prompt,
                after,
            } => {
                let source = source(after.as_ref());
                self.runner
                    .start(job, agent, project, title, prompt, source);
            }
            Effect::TellJob { job, text } => {
                if let Some(job) = state.job(job) {
                    self.runner.tell(job, text, source(job.after.as_ref()));
                }
            }
            Effect::AnswerJob {
                job,
                approval,
                allow,
            } => self.runner.answer(job, approval, allow),
            Effect::StopJob(job) => self.runner.stop(job),
            Effect::ForgetJob(job) => self.runner.forget(*job),
            Effect::WatchMicrophones(on) => self.voice.watch_microphones(on),
            Effect::ListVoices => self.voice.list_voices(),
            Effect::PlaySample { voice, url } => self.voice.play_sample(voice, url),
            Effect::Save => {}
        }
    }
}
