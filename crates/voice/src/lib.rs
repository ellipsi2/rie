//! rie's ears and mouth. ElevenLabs turns speech into text and text into speech; nothing
//! here understands what was said.
//!
//! The microphone is open only between [`Voice::start_listening`] and
//! [`Voice::finish_listening`]; `hold.rs` says how that is kept.

mod clean;
mod devices;
mod hear;
mod hold;
mod key;
mod service;
mod speak;
mod trouble;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rie_core::{Input, Knob, MessageId, Report, Tuning};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use devices::{
    Ask, Microphone, Open, Playback, Sink, Speaker, SystemMicrophone, SystemSpeaker,
};
pub use key::{KeyStore, Keychain};
pub use trouble::Trouble;

use hold::Hold;
use service::Service;
use speak::{Line, Reply, Talk};

/// How often the connected microphones are looked at while someone watches.
const LOOK: Duration = Duration::from_secs(1);

#[derive(Clone, Debug)]
pub struct Config {
    pub hearing_model: String,
    /// Names the recogniser should expect to hear.
    pub keyterms: Vec<String>,
    /// Where the service answers.
    pub address: String,
    /// How long to wait for the service to answer before giving up.
    pub patience: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hearing_model: "scribe_v3_live".into(),
            keyterms: ["Claude Code", "Codex", "Antigravity", "rie"]
                .map(String::from)
                .into(),
            address: "https://api.elevenlabs.io".into(),
            patience: Duration::from_secs(10),
        }
    }
}

/// The outside things `Voice` touches besides the network.
pub struct Parts {
    pub microphone: Arc<dyn Microphone>,
    pub speaker: Arc<dyn Speaker>,
    pub key: Arc<dyn KeyStore>,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            microphone: Arc::new(SystemMicrophone),
            speaker: Arc::new(SystemSpeaker),
            key: Arc::new(Keychain),
        }
    }
}

pub struct Voice {
    service: Arc<Service>,
    microphone: Arc<dyn Microphone>,
    speaker: Arc<dyn Speaker>,
    report: Report,
    /// Whether the microphone button is down. Speech waits for it to come up.
    listening: watch::Sender<bool>,
    hold: Mutex<Option<Hold>>,
    talk: Mutex<Option<Talk>>,
    watching: Mutex<Option<JoinHandle<()>>>,
    /// `None` only while dropping.
    runtime: Option<Runtime>,
}

impl Voice {
    pub fn new(config: Config, report: Report) -> Self {
        Self::with_parts(config, Parts::default(), report)
    }

    pub fn with_parts(config: Config, parts: Parts, report: Report) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rie-voice")
            .enable_all()
            .build()
            .expect("the system can start a thread");
        Self {
            service: Arc::new(Service::new(config, parts.key)),
            microphone: parts.microphone,
            speaker: parts.speaker,
            report,
            listening: watch::Sender::new(false),
            hold: Mutex::new(None),
            talk: Mutex::new(None),
            watching: Mutex::new(None),
            runtime: Some(runtime),
        }
    }

    /// Opens the microphone with this id, or the one the system is set to. Leads to exactly one
    /// `Heard`, which is never empty, or `HearingFailed`.
    pub fn start_listening(&self, microphone: Option<String>, tuning: &Tuning) {
        let wanted = hear::Wanted::new(tuning);
        let ask = Ask {
            id: microphone,
            rate: wanted.recorded,
            input: tuning.number(Knob::MicInput),
        };
        let mut current = lock(&self.hold);
        if let Some(old) = current.take() {
            old.release();
        }
        let (hold, sounds) = Hold::begin(
            self.microphone.clone(),
            ask,
            self.listening.clone(),
            self.report.clone(),
        );
        *current = Some(hold.clone());
        drop(current);

        let (service, report) = (self.service.clone(), self.report.clone());
        self.spawn(async move {
            let heard = hear::listen(&service, &wanted, sounds, &report).await;
            // The session can end while the button is still down.
            hold.release();
            report(match heard {
                Ok(text) => Input::Heard(text),
                Err(trouble) => Input::HearingFailed(trouble.sentence().into()),
            });
        });
    }

    /// Closes the microphone. Nothing recorded after this returns is kept or sent.
    pub fn finish_listening(&self) {
        if let Some(hold) = lock(&self.hold).take() {
            hold.release();
        }
    }

    /// Silences the speaker and forgets what was queued. Hushed messages report nothing more.
    pub fn hush(&self) {
        if let Some(talk) = lock(&self.talk).take() {
            talk.hush();
        }
    }

    /// Reads `text` aloud after everything queued before it, in the voice with this id or
    /// the first one of the account.
    pub fn speak(&self, message: MessageId, voice: Option<String>, text: String, tuning: &Tuning) {
        self.queue(Line::Reply(Reply {
            message,
            voice,
            text,
            model: tuning.get(Knob::SpeechModel),
            rate: rate(tuning, Knob::SpeechRate),
            lips: tuning.is_on(Knob::Lips),
        }));
    }

    /// Plays the recording at `url` after everything queued before it. Leads to one
    /// `SampleEnded` or `SampleFailed` unless it is hushed.
    pub fn play_sample(&self, voice: String, url: String) {
        self.queue(Line::Sample { voice, url });
    }

    /// Asks for the voices of the account. Leads to one `Voices` or `VoicesFailed`.
    pub fn list_voices(&self) {
        let (service, report) = (self.service.clone(), self.report.clone());
        self.spawn(async move {
            report(match service.voices().await {
                Ok(voices) => Input::Voices(voices),
                Err(trouble) => Input::VoicesFailed(trouble.no_list().into()),
            });
        });
    }

    /// Reports the connected microphones now and whenever they change, until told to stop.
    /// Opens none of them.
    pub fn watch_microphones(&self, on: bool) {
        let mut watching = lock(&self.watching);
        if let Some(old) = watching.take() {
            old.abort();
        }
        if !on {
            return;
        }
        let (microphone, report) = (self.microphone.clone(), self.report.clone());
        *watching = Some(self.runtime().spawn(async move {
            let mut known = None;
            loop {
                let microphone = microphone.clone();
                let now = tokio::task::spawn_blocking(move || microphone.list()).await;
                if let Ok(now) = now
                    && known.as_ref() != Some(&now)
                {
                    report(Input::Microphones(now.clone()));
                    known = Some(now);
                }
                tokio::time::sleep(LOOK).await;
            }
        }));
    }

    fn queue(&self, line: Line) {
        lock(&self.talk)
            .get_or_insert_with(|| {
                let (talk, work) = Talk::new(
                    self.service.clone(),
                    self.speaker.clone(),
                    self.report.clone(),
                    self.listening.subscribe(),
                );
                talk.run(self.runtime().spawn(work))
            })
            .queue(line);
    }

    fn runtime(&self) -> &Runtime {
        self.runtime.as_ref().expect("taken only in drop")
    }

    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.runtime().spawn(work);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.finish_listening();
        self.hush();
        if let Some(runtime) = self.runtime.take() {
            // A Keychain question may still be on screen; do not wait for its answer.
            runtime.shutdown_background();
        }
    }
}

fn rate(tuning: &Tuning, knob: Knob) -> u32 {
    tuning.get(knob).parse().expect("the table holds numbers")
}

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}
