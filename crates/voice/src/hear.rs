use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use rie_core::{Input, Knob, Report, Tuning};
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::clean::{self, Cleaner};
use crate::hold::Sounds;
use crate::service::Service;
use crate::{Trouble, rate};

type Line = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The service recommends pieces of 0.1 to 1 second.
const PIECE: f32 = 0.1;
/// The service refuses to commit a sliver of sound, so a short word is padded with silence.
const SHORTEST: f32 = 0.5;
/// The service commits by itself after about 36 seconds. Doing it earlier, in a pause if there
/// is one, keeps every commit ours and so countable. From when on a pause will do is the
/// user's choice; this is where it is done without one.
const TOO_LONG: f32 = 34.0;
/// Average loudness below which a piece counts as a pause.
const QUIET: i64 = 300;

/// A press with less sound than this was a click.
const TAP: f32 = 0.3;
/// The highest sample an input with nothing plugged into it reaches.
const HISS: u16 = 60;

#[derive(Deserialize)]
struct Event {
    message_type: String,
    #[serde(default)]
    text: String,
}

/// How one press is to be heard.
#[derive(Clone)]
pub(crate) struct Wanted {
    /// Samples a second from the microphone.
    pub(crate) recorded: u32,
    /// Samples a second to the service.
    rate: u32,
    /// Whether the noise is taken out in between.
    clean: bool,
    /// Seconds after which a pause ends a part.
    cut: usize,
    /// Whether the recogniser is told the names of the tools.
    names: bool,
    /// The main language and the other one.
    languages: (Option<&'static str>, Option<&'static str>),
}

impl Wanted {
    pub(crate) fn new(tuning: &Tuning) -> Self {
        let rate = rate(tuning, Knob::MicRate);
        let clean = tuning.is_on(Knob::Denoise);
        Self {
            recorded: if clean { clean::RATE } else { rate },
            rate,
            clean,
            cut: tuning.number(Knob::Cut).unwrap_or(20),
            names: tuning.is_on(Knob::Names),
            languages: match tuning.get(Knob::Language) {
                "ko" => (Some("ko"), None),
                "en" => (Some("en"), None),
                "any" => (None, None),
                _ => (Some("ko"), Some("en")),
            },
        }
    }

    fn samples(&self, seconds: f32) -> usize {
        (self.rate as f32 * seconds) as usize
    }
}

/// What came out of the microphone during one press.
struct Recorded {
    samples: usize,
    peak: u16,
    cleaner: Option<Cleaner>,
}

impl Recorded {
    fn new(wanted: &Wanted) -> Self {
        Self {
            samples: 0,
            peak: 0,
            cleaner: wanted.clean.then(|| Cleaner::new(wanted.rate)),
        }
    }

    /// Gives back what is ready to be sent.
    fn add(&mut self, samples: Vec<i16>) -> Vec<i16> {
        self.samples += samples.len();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max();
        self.peak = self.peak.max(peak.unwrap_or(0));
        match &mut self.cleaner {
            Some(cleaner) => cleaner.clean(&samples),
            None => samples,
        }
    }

    /// What was held back until the button came up.
    fn rest(&mut self) -> Vec<i16> {
        self.cleaner.as_mut().map(Cleaner::rest).unwrap_or_default()
    }

    /// Why there are no words.
    fn trouble(&self, wanted: &Wanted) -> Trouble {
        if (self.samples as f32) < wanted.recorded as f32 * TAP {
            Trouble::TooShort
        } else if self.peak < HISS {
            Trouble::Silent
        } else {
            Trouble::NoWords
        }
    }
}

/// Turns one press of the button into text, which is never empty. Reports the transcript so
/// far on the way.
pub(crate) async fn listen(
    service: &Service,
    wanted: &Wanted,
    sounds: Sounds,
    report: &Report,
) -> Result<String, Trouble> {
    let mut recorded = Recorded::new(wanted);
    let text = transcribe(service, wanted, sounds, report, &mut recorded).await?;
    if text.is_empty() {
        return Err(recorded.trouble(wanted));
    }
    Ok(text)
}

async fn transcribe(
    service: &Service,
    wanted: &Wanted,
    mut sounds: Sounds,
    report: &Report,
    recorded: &mut Recorded,
) -> Result<String, Trouble> {
    let mut waiting = Vec::new();
    let mut released = false;
    let connecting = connect(service, wanted);
    tokio::pin!(connecting);
    let line = loop {
        tokio::select! {
            line = &mut connecting => break line?,
            sound = sounds.recv(), if !released => match sound {
                Some(samples) => {
                    waiting.extend(recorded.add(samples?));
                }
                None => {
                    waiting.extend(recorded.rest());
                    if waiting.is_empty() {
                        return Ok(String::new());
                    }
                    released = true;
                }
            },
        }
    };

    let patience = service.config.patience;
    let mut call = Call {
        line,
        wanted: wanted.clone(),
        patience,
        waiting,
        uncommitted: 0,
        owed: 0,
    };
    let mut transcript = Transcript::default();
    let mut deadline = Instant::now() + patience;
    let mut sent = if released {
        call.send_last().await
    } else {
        call.send_pieces().await
    };
    loop {
        if sent.is_err() {
            // The service says why before it hangs up, so read on until it has.
            released = true;
        } else if released && call.owed == 0 {
            return Ok(transcript.whole());
        }
        tokio::select! {
            sound = sounds.recv(), if !released => match sound {
                Some(samples) => {
                    call.waiting.extend(recorded.add(samples?));
                    sent = call.send_pieces().await;
                    deadline = Instant::now() + patience;
                }
                None => {
                    released = true;
                    call.waiting.extend(recorded.rest());
                    sent = call.send_last().await;
                    deadline = Instant::now() + patience;
                }
            },
            message = call.line.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => {
                        return Err(Trouble::Unreachable);
                    }
                    Some(Ok(_)) => continue,
                };
                let event: Event = serde_json::from_str(&text).map_err(|_| Trouble::Failed)?;
                match event.message_type.as_str() {
                    "partial_transcript" => transcript.partial = event.text,
                    "committed_transcript" => {
                        transcript.commit(&event.text);
                        call.owed = call.owed.saturating_sub(1);
                    }
                    "insufficient_audio_activity" => return Ok(transcript.whole()),
                    "auth_error" => return Err(service.refused(Trouble::BadKey)),
                    "quota_exceeded" => return Err(Trouble::NoCredit),
                    "unaccepted_terms" => return Err(Trouble::Terms),
                    "rate_limited" | "queue_overflow" | "resource_exhausted" => {
                        return Err(Trouble::Busy);
                    }
                    "error" | "commit_throttled" | "transcriber_error" | "input_error"
                    | "invalid_request" | "chunk_size_exceeded" | "session_time_limit_exceeded" => {
                        return Err(Trouble::Failed);
                    }
                    _ => continue,
                }
                if let Some(whole) = transcript.news() {
                    report(Input::Hearing(whole));
                }
            }
            () = sleep_until(deadline), if released => return Err(Trouble::Failed),
        }
    }
}

struct Call {
    line: Line,
    wanted: Wanted,
    patience: Duration,
    /// Recorded but not sent yet.
    waiting: Vec<i16>,
    /// How many samples were sent since the last commit.
    uncommitted: usize,
    /// Commits the service has not answered yet.
    owed: usize,
}

struct HungUp;

impl Call {
    async fn send_pieces(&mut self) -> Result<(), HungUp> {
        while self.waiting.len() >= self.wanted.samples(PIECE) {
            let rest = self
                .waiting
                .split_off(self.waiting.len().min(self.wanted.samples(1.0)));
            let piece = std::mem::replace(&mut self.waiting, rest);
            let so_far = self.uncommitted + piece.len();
            let commit = so_far >= self.wanted.samples(TOO_LONG)
                || (so_far >= self.wanted.samples(self.wanted.cut as f32) && is_quiet(&piece));
            self.send(&piece, commit).await?;
        }
        Ok(())
    }

    async fn send_last(&mut self) -> Result<(), HungUp> {
        self.send_pieces().await?;
        let total = self.uncommitted + self.waiting.len();
        if total == 0 {
            return Ok(());
        }
        let mut piece = std::mem::take(&mut self.waiting);
        let shortest = self.wanted.samples(SHORTEST);
        if total < shortest {
            piece.resize(shortest - self.uncommitted, 0);
        }
        self.send(&piece, true).await
    }

    async fn send(&mut self, piece: &[i16], commit: bool) -> Result<(), HungUp> {
        let bytes: Vec<u8> = piece.iter().flat_map(|s| s.to_le_bytes()).collect();
        let message = serde_json::json!({
            "message_type": "input_audio_chunk",
            "audio_base_64": STANDARD.encode(bytes),
            "commit": commit,
            "sample_rate": self.wanted.rate,
        });
        let sending = self.line.send(Message::text(message.to_string()));
        match timeout(self.patience, sending).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) | Err(_) => return Err(HungUp),
        }
        self.uncommitted += piece.len();
        if commit {
            self.owed += 1;
            self.uncommitted = 0;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Transcript {
    committed: String,
    partial: String,
    told: String,
}

impl Transcript {
    fn commit(&mut self, text: &str) {
        self.partial.clear();
        join(&mut self.committed, text);
    }

    fn whole(&self) -> String {
        let mut whole = self.committed.clone();
        join(&mut whole, &self.partial);
        whole
    }

    fn news(&mut self) -> Option<String> {
        let whole = self.whole();
        (whole != self.told).then(|| {
            self.told.clone_from(&whole);
            whole
        })
    }
}

fn join(whole: &mut String, more: &str) {
    let more = more.trim();
    if !whole.is_empty() && !more.is_empty() {
        whole.push(' ');
    }
    whole.push_str(more);
}

fn is_quiet(piece: &[i16]) -> bool {
    let sum: i64 = piece.iter().map(|s| i64::from(*s).abs()).sum();
    sum < QUIET * piece.len() as i64
}

async fn connect(service: &Service, wanted: &Wanted) -> Result<Line, Trouble> {
    let config = &service.config;
    let mut url = service.url(&["v1", "speech-to-text", "realtime"])?;
    url.query_pairs_mut()
        .append_pair("model_id", &config.hearing_model)
        .append_pair("audio_format", &format!("pcm_{}", wanted.rate))
        .append_pair("commit_strategy", "manual");
    let (language, other) = wanted.languages;
    let names = config.keyterms.iter().filter(|_| wanted.names);
    url.query_pairs_mut()
        .extend_pairs(language.map(|code| ("language_code", code)))
        .extend_pairs(other.map(|code| ("secondary_languages", code)))
        .extend_pairs(names.map(|name| ("keyterms", name)));
    let scheme = if url.scheme() == "http" { "ws" } else { "wss" };
    url.set_scheme(scheme).map_err(|()| Trouble::Unreachable)?;

    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| Trouble::Unreachable)?;
    request
        .headers_mut()
        .insert("xi-api-key", service.key().await?);
    match timeout(config.patience, connect_async(request)).await {
        Ok(Ok((line, _))) => Ok(line),
        Ok(Err(Error::Http(answer))) => {
            Err(service.refused(Trouble::from_status(answer.status().as_u16())))
        }
        Ok(Err(_)) | Err(_) => Err(Trouble::Unreachable),
    }
}
