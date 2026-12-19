//! A stand-in for ElevenLabs on this machine, and a microphone, a speaker and a key store
//! that tests drive by hand. Nothing here reaches a device or another computer.
#![allow(dead_code, reason = "each test file uses a part of it")]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rie_core::{Input, Knob, Microphones, Report, Tuning};
use rie_voice::*;
use serde_json::{Value, json};

/// What replies are asked for and played at in these tests.
pub const SPOKEN_RATE: u32 = 48_000;

pub const KEY: &str = "sk_secret_for_tests";
const SOON: Duration = Duration::from_secs(3);

/// How the fake service behaves.
#[derive(Clone, Default)]
pub struct Manner {
    /// Answer every request with this status.
    pub status: Option<u16>,
    /// Send this message as soon as a listening line opens, then hang up.
    pub refuse: Option<&'static str>,
    /// Take this long to open a listening line.
    pub slow: Duration,
    /// Never answer a commit.
    pub mute: bool,
    /// Hang up after this many pieces of sound.
    pub drop_after: Option<usize>,
    /// What each commit turns out to say.
    pub commits: Vec<&'static str>,
    /// The bodies of spoken replies, in order, in pieces. An empty piece waits for `go_on`.
    pub speech: Vec<Vec<Vec<u8>>>,
    pub no_voices: bool,
    /// Answer requests for the sample with something that is no sound.
    pub bad_sample: bool,
}

#[derive(Default)]
pub struct Seen {
    pub samples: Vec<i16>,
    pub commits: usize,
    pub lines: usize,
    pub query: String,
    pub keys: Vec<String>,
    pub voices: Vec<String>,
    /// The sound each reply was asked for in.
    pub formats: Vec<String>,
    pub bodies: Vec<Value>,
    /// The headers each request for a sample came with.
    pub sample_headers: Vec<HeaderMap>,
}

#[derive(Clone)]
struct Service {
    manner: Arc<Manner>,
    seen: Arc<Mutex<Seen>>,
    go_on: Arc<tokio::sync::Semaphore>,
}

pub struct World {
    pub address: String,
    pub voice: Option<Voice>,
    pub mic: Arc<FakeMic>,
    pub speaker: Arc<FakeSpeaker>,
    pub key: Arc<FakeKey>,
    pub seen: Arc<Mutex<Seen>>,
    /// Kept apart from the other reports.
    pub loudness: Arc<Mutex<Vec<u8>>>,
    /// The same for how loud the replies are.
    pub mouth: Arc<Mutex<Vec<u8>>>,
    reports: mpsc::Receiver<Input>,
    go_on: Arc<tokio::sync::Semaphore>,
    _service: tokio::runtime::Runtime,
}

pub struct FakeKey(pub Mutex<Option<String>>);

impl KeyStore for FakeKey {
    fn read(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Default)]
pub struct FakeMic {
    sink: Mutex<Option<Arc<Sink>>>,
    pub opened: AtomicUsize,
    pub is_open: Arc<AtomicBool>,
    pub broken: AtomicBool,
    /// How long the device takes to open.
    pub slow: Mutex<Duration>,
    pub connected: Mutex<Microphones>,
    /// The ids asked for.
    pub ids: Mutex<Vec<Option<String>>>,
    pub asks: Mutex<Vec<Ask>>,
}

struct OpenMic(Arc<AtomicBool>);

impl Open for OpenMic {}

impl Drop for OpenMic {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

impl Microphone for FakeMic {
    fn list(&self) -> Microphones {
        self.connected.lock().unwrap().clone()
    }

    fn open(&self, ask: &Ask, sink: Sink) -> Result<Box<dyn Open>, Trouble> {
        self.ids.lock().unwrap().push(ask.id.clone());
        self.asks.lock().unwrap().push(ask.clone());
        self.opened.fetch_add(1, SeqCst);
        let slow = *self.slow.lock().unwrap();
        std::thread::sleep(slow);
        if self.broken.load(SeqCst) {
            return Err(Trouble::NoMicrophone);
        }
        *self.sink.lock().unwrap() = Some(Arc::new(sink));
        self.is_open.store(true, SeqCst);
        Ok(Box::new(OpenMic(self.is_open.clone())))
    }
}

impl FakeMic {
    pub fn hears_at_all(&self) -> bool {
        self.sink.lock().unwrap().is_some()
    }

    /// Delivers sound through the last sink, even after the device was closed: a driver may
    /// still be in the middle of a callback.
    pub fn hears(&self, samples: &[i16]) {
        let sink = self.sink.lock().unwrap().clone();
        sink.expect("the microphone was opened once")(samples);
    }
}

#[derive(Default)]
pub struct FakeSpeaker {
    pub sounds: Mutex<Vec<Arc<Sound>>>,
}

#[derive(Default)]
pub struct Sound {
    pub rate: u32,
    pub pushed: Mutex<Vec<i16>>,
    /// How far the speaker could have got by now.
    pub clock: AtomicU64,
    pub finished: AtomicBool,
    pub silenced: AtomicBool,
}

struct FakePlayback(Arc<Sound>);

impl Speaker for FakeSpeaker {
    fn open(&self, rate: u32) -> Result<Box<dyn Playback>, Trouble> {
        let sound = Arc::new(Sound {
            rate,
            ..Sound::default()
        });
        self.sounds.lock().unwrap().push(sound.clone());
        Ok(Box::new(FakePlayback(sound)))
    }
}

impl Playback for FakePlayback {
    fn push(&mut self, samples: &[i16]) -> usize {
        // A real speaker takes only what fits.
        let taken = samples.len().min(5_000);
        self.0.pushed.lock().unwrap().extend(&samples[..taken]);
        taken
    }
    fn finish(&mut self) {
        self.0.finished.store(true, SeqCst);
    }
    fn heard(&self) -> u64 {
        let pushed = self.0.pushed.lock().unwrap().len() as u64;
        self.0.clock.load(SeqCst).min(pushed)
    }
    fn over(&self) -> bool {
        self.0.finished.load(SeqCst) && self.heard() == self.0.pushed.lock().unwrap().len() as u64
    }
}

impl Drop for FakePlayback {
    fn drop(&mut self) {
        self.0.silenced.store(true, SeqCst);
    }
}

impl Sound {
    pub fn play_until(&self, seconds: f64) {
        let samples = (seconds * f64::from(self.rate)) as u64;
        self.clock.store(samples, SeqCst);
    }
}

impl World {
    pub fn new(manner: Manner) -> Self {
        Self::with(manner, |_| {})
    }

    pub fn with(manner: Manner, change: impl FnOnce(&mut Config)) -> Self {
        let service = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let state = Service {
            manner: Arc::new(manner),
            seen: Arc::default(),
            go_on: Arc::new(tokio::sync::Semaphore::new(0)),
        };
        let (seen, go_on) = (state.seen.clone(), state.go_on.clone());
        let listener = service
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new()
            .route("/v1/speech-to-text/realtime", get(hear))
            .route("/v2/voices", get(voices))
            .route("/sample.mp3", get(sample))
            .route(
                "/v1/text-to-speech/{voice}/stream/with-timestamps",
                post(speak),
            )
            .with_state(state);
        service.spawn(async move { axum::serve(listener, routes).await });

        let mut config = Config {
            address: address.clone(),
            patience: Duration::from_millis(600),
            ..Config::default()
        };
        change(&mut config);
        let mic = Arc::new(FakeMic::default());
        let speaker = Arc::new(FakeSpeaker::default());
        let key = Arc::new(FakeKey(Mutex::new(Some(KEY.into()))));
        let parts = Parts {
            microphone: mic.clone(),
            speaker: speaker.clone(),
            key: key.clone(),
        };
        let (send, reports) = mpsc::channel();
        let loudness = Arc::new(Mutex::new(Vec::new()));
        let heard = loudness.clone();
        let mouth = Arc::new(Mutex::new(Vec::new()));
        let lips = mouth.clone();
        let report: Report = Arc::new(move |input| {
            if let Input::Loudness(loudness) = input {
                heard.lock().unwrap().push(loudness);
            } else if let Input::VoiceLoudness(loudness) = input {
                lips.lock().unwrap().push(loudness);
            } else {
                let _ = send.send(input);
            }
        });
        Self {
            address,
            voice: Some(Voice::with_parts(config, parts, report)),
            mic,
            speaker,
            key,
            seen,
            loudness,
            mouth,
            reports,
            go_on,
            _service: service,
        }
    }

    pub fn voice(&self) -> &Voice {
        self.voice.as_ref().unwrap()
    }

    pub fn go_on(&self) {
        self.go_on.add_permits(1);
    }

    pub fn next(&self) -> Input {
        self.reports.recv_timeout(SOON).expect("a report in time")
    }

    /// Reports up to and including the first one that ends a press of the button.
    pub fn until_heard(&self) -> Vec<Input> {
        let mut all = vec![self.next()];
        while !matches!(all.last(), Some(Input::Heard(_) | Input::HearingFailed(_))) {
            all.push(self.next());
        }
        all
    }

    pub fn nothing_more(&self) {
        let more = self.reports.recv_timeout(Duration::from_millis(150));
        assert_eq!(more, Err(mpsc::RecvTimeoutError::Timeout));
    }

    pub fn hold(&self) {
        self.hold_with(&listening());
    }

    pub fn hold_with(&self, tuning: &Tuning) {
        self.voice().start_listening(None, tuning);
        eventually("the microphone opens", || self.mic.is_open.load(SeqCst));
    }

    /// The `n`th reply that reached the speaker.
    pub fn sound(&self, n: usize) -> Arc<Sound> {
        eventually("the speaker opens", || {
            self.speaker.sounds.lock().unwrap().len() > n
        });
        self.speaker.sounds.lock().unwrap()[n].clone()
    }
}

/// The tests count in seconds of 16,000 samples, and look for the very samples they recorded.
pub fn listening() -> Tuning {
    tuned(&[(Knob::MicRate, "16000"), (Knob::Denoise, "off")])
}

pub fn tuned(values: &[(Knob, &str)]) -> Tuning {
    let mut tuning = Tuning::default();
    for (knob, value) in values {
        tuning.set(*knob, value);
    }
    tuning
}

pub fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < SOON, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// One line of a spoken reply: `seconds` of sound, and the characters with their start times.
pub fn line(seconds: f64, characters: &[(&str, f64)]) -> Vec<u8> {
    loud_line(seconds, 1, characters)
}

pub fn loud_line(seconds: f64, sample: i16, characters: &[(&str, f64)]) -> Vec<u8> {
    let samples = (seconds * f64::from(SPOKEN_RATE)) as usize;
    let audio = STANDARD.encode(sample.to_le_bytes().repeat(samples));
    let mut line = json!({
        "audio_base64": audio,
        "alignment": {
            "characters": characters.iter().map(|c| c.0).collect::<Vec<_>>(),
            "character_start_times_seconds": characters.iter().map(|c| c.1).collect::<Vec<_>>(),
            "character_end_times_seconds": characters.iter().map(|c| c.1).collect::<Vec<_>>(),
        },
        "normalized_alignment": null,
    })
    .to_string()
    .into_bytes();
    line.push(b'\n');
    line
}

impl Service {
    /// Notes the key and refuses if told to.
    fn enter(&self, headers: &HeaderMap) -> Result<(), Response> {
        let key = headers["xi-api-key"].to_str().unwrap().to_owned();
        self.seen.lock().unwrap().keys.push(key);
        match self.manner.status {
            Some(status) => Err((StatusCode::from_u16(status).unwrap(), "no").into_response()),
            None => Ok(()),
        }
    }
}

async fn sample(State(service): State<Service>, headers: HeaderMap) -> Response {
    service.seen.lock().unwrap().sample_headers.push(headers);
    if service.manner.bad_sample {
        return "no sound".into_response();
    }
    include_bytes!("sample.mp3").as_slice().into_response()
}

/// Two pages: the second one has the voice that knows Korean.
async fn voices(
    State(service): State<Service>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if let Err(refusal) = service.enter(&headers) {
        return refusal;
    }
    if service.manner.no_voices {
        let none = json!({"voices": [], "has_more": false, "total_count": 0});
        return axum::Json(none).into_response();
    }
    let page = if query.is_some_and(|q| q.contains("next_page_token=more")) {
        json!({"voices": [{
            "voice_id": "third", "name": "C", "preview_url": "https://x.example/en.mp3",
            "verified_languages": [
                {"language": "en", "model_id": "m", "preview_url": "https://x.example/en2.mp3"},
                {"language": "ko", "model_id": "m", "preview_url": null},
                {"language": "ko", "model_id": "m", "preview_url": "https://x.example/ko.mp3"},
            ],
        }], "has_more": false, "next_page_token": null, "total_count": 3})
    } else {
        json!({"voices": [
            {"voice_id": "first", "name": "A", "preview_url": "https://x.example/a.mp3",
             "verified_languages": null},
            {"voice_id": "second", "name": "B", "preview_url": null},
        ], "has_more": true, "next_page_token": "more", "total_count": 3})
    };
    axum::Json(page).into_response()
}

async fn speak(
    State(service): State<Service>,
    Path(voice): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(refusal) = service.enter(&headers) {
        return refusal;
    }
    let nth = {
        let mut seen = service.seen.lock().unwrap();
        seen.voices.push(voice);
        let query = query.unwrap_or_default();
        let format = query.strip_prefix("output_format=");
        seen.formats.push(format.unwrap_or_default().into());
        seen.bodies.push(serde_json::from_slice(&body).unwrap());
        seen.bodies.len() - 1
    };
    let pieces = service.manner.speech[nth].clone();
    let go_on = service.go_on.clone();
    let stream = futures_util::stream::unfold(pieces.into_iter(), move |mut pieces| {
        let go_on = go_on.clone();
        async move {
            let mut piece = pieces.next()?;
            while piece.is_empty() {
                go_on.acquire().await.unwrap().forget();
                piece = pieces.next()?;
            }
            Some((Ok::<_, std::io::Error>(piece), pieces))
        }
    });
    Body::from_stream(stream).into_response()
}

async fn hear(
    State(service): State<Service>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    tokio::time::sleep(service.manner.slow).await;
    if let Err(refusal) = service.enter(&headers) {
        return refusal;
    }
    service.seen.lock().unwrap().query = query.unwrap_or_default();
    upgrade.on_upgrade(move |line| transcribe(service, line))
}

async fn transcribe(service: Service, mut line: WebSocket) {
    async fn tell(line: &mut WebSocket, message: Value) {
        let _ = line.send(Message::text(message.to_string())).await;
    }
    let manner = service.manner.clone();
    service.seen.lock().unwrap().lines += 1;
    if let Some(kind) = manner.refuse {
        let secret = format!("the key {KEY} is wrong");
        tell(&mut line, json!({"message_type": kind, "error": secret})).await;
        // Hangs up the way a server does, after the other side has. Windows throws away what
        // was not read yet when a line breaks off while sound is still being sent.
        let _ = line.send(Message::Close(None)).await;
        while let Some(Ok(_)) = line.recv().await {}
        return;
    }
    tell(
        &mut line,
        json!({"message_type": "session_started", "session_id": "1", "config": {}}),
    )
    .await;
    let mut pieces = 0;
    while let Some(Ok(message)) = line.recv().await {
        let Message::Text(text) = message else {
            continue;
        };
        let piece: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(piece["message_type"], "input_audio_chunk");
        assert_eq!(piece["sample_rate"], 16_000);
        let bytes = STANDARD
            .decode(piece["audio_base_64"].as_str().unwrap())
            .unwrap();
        assert!(bytes.len() <= 32_000, "at most a second at a time");
        let nth = {
            let mut seen = service.seen.lock().unwrap();
            seen.samples
                .extend(bytes.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)));
            let nth = seen.commits;
            seen.commits += usize::from(piece["commit"].as_bool().unwrap());
            nth
        };
        pieces += 1;
        if manner.drop_after == Some(pieces) {
            return;
        }
        let words = manner.commits.get(nth).copied().unwrap_or("");
        if piece["commit"] == true {
            if !manner.mute {
                tell(
                    &mut line,
                    json!({"message_type": "committed_transcript", "text": words}),
                )
                .await;
            }
        } else {
            let partial = words.split(' ').next().unwrap();
            tell(
                &mut line,
                json!({"message_type": "partial_transcript", "text": partial, "turn_probability": 0.1}),
            )
            .await;
        }
    }
}

/// The values each query parameter was given.
pub fn query(seen: &Seen) -> HashMap<String, Vec<String>> {
    let url = reqwest::Url::parse(&format!("http://x/?{}", seen.query)).unwrap();
    let mut all: HashMap<String, Vec<String>> = HashMap::new();
    for (name, value) in url.query_pairs() {
        all.entry(name.into()).or_default().push(value.into());
    }
    all
}
