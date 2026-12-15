use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rie_core::{Input, MessageId, Report, Speaking};
use rune_media::AudioClip;
use serde::Deserialize;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval};

use crate::hold::{loudness, moment};
use crate::service::Service;
use crate::{Playback, Speaker, Trouble, lock};

/// How often the speaker is fed and the words are counted.
const TICK: Duration = Duration::from_millis(20);

/// Everything said between two hushes.
pub(crate) struct Talk {
    queue: mpsc::UnboundedSender<Line>,
    mouth: Arc<Mutex<Mouth>>,
    work: Option<JoinHandle<()>>,
}

/// One thing to play.
pub(crate) enum Line {
    Reply(Reply),
    Sample { voice: String, url: String },
}

pub(crate) struct Reply {
    pub(crate) message: MessageId,
    pub(crate) voice: Option<String>,
    pub(crate) text: String,
    pub(crate) model: &'static str,
    /// Samples a second.
    pub(crate) rate: u32,
    /// Whether to report how loud it is while it plays.
    pub(crate) lips: bool,
}

/// Shared with the caller so that a hush is heard before it returns.
enum Mouth {
    Closed,
    Open(Box<dyn Playback>),
    Hushed,
}

impl Talk {
    pub(crate) fn new(
        service: Arc<Service>,
        speaker: Arc<dyn Speaker>,
        report: Report,
        mut listening: watch::Receiver<bool>,
    ) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let (queue, mut queued) = mpsc::unbounded_channel::<Line>();
        let mouth = Arc::new(Mutex::new(Mouth::Closed));
        let talk = Self {
            queue,
            mouth: mouth.clone(),
            work: None,
        };
        let work = async move {
            while let Some(line) = queued.recv().await {
                // The microphone would hear rie talk.
                if listening.wait_for(|on| !on).await.is_err() {
                    return;
                }
                let news = match line {
                    Line::Reply(reply) => {
                        let message = reply.message;
                        match say(&service, &*speaker, &reply, &mouth, &report).await {
                            Ok(()) => Input::SpeechEnded(message),
                            Err(trouble) => Input::SpeechFailed {
                                message,
                                why: trouble.silence().into(),
                            },
                        }
                    }
                    Line::Sample { voice, url } => {
                        match play_sample(&service, &*speaker, &url, &mouth).await {
                            Ok(()) => Input::SampleEnded(voice),
                            Err(trouble) => Input::SampleFailed {
                                voice,
                                why: trouble.no_sample().into(),
                            },
                        }
                    }
                };
                if !close(&mouth) {
                    return;
                }
                report(news);
            }
        };
        (talk, work)
    }

    pub(crate) fn run(mut self, work: JoinHandle<()>) -> Self {
        self.work = Some(work);
        self
    }

    pub(crate) fn queue(&self, line: Line) {
        let _ = self.queue.send(line);
    }

    pub(crate) fn hush(self) {
        if let Some(work) = &self.work {
            work.abort();
        }
        *lock(&self.mouth) = Mouth::Hushed;
    }
}

/// Says whether more may be said.
fn close(mouth: &Mutex<Mouth>) -> bool {
    let mut mouth = lock(mouth);
    let hushed = matches!(*mouth, Mouth::Hushed);
    if !hushed {
        *mouth = Mouth::Closed;
    }
    !hushed
}

/// Opens the speaker without holding up a hush meanwhile.
fn open(mouth: &Mutex<Mouth>, speaker: &dyn Speaker, rate: u32) -> Result<(), Trouble> {
    let playback = speaker.open(rate)?;
    let mut mouth = lock(mouth);
    if matches!(*mouth, Mouth::Closed) {
        *mouth = Mouth::Open(playback);
    }
    Ok(())
}

async fn play_sample(
    service: &Service,
    speaker: &dyn Speaker,
    url: &str,
    mouth: &Mutex<Mouth>,
) -> Result<(), Trouble> {
    let bytes = service.sample(url).await?;
    let clip = tokio::task::spawn_blocking(move || AudioClip::decode(bytes))
        .await
        .map_err(|_| Trouble::Failed)?
        .map_err(|_| Trouble::Failed)?;
    let channels = usize::from(clip.channels());
    let samples: Vec<i16> = clip
        .samples()
        .chunks_exact(channels)
        .map(|frame| {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            (mono.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
        })
        .collect();
    open(mouth, speaker, clip.sample_rate())?;

    let mut pushed = 0;
    let mut finished = false;
    let mut heard = 0;
    let mut moved = Instant::now();
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let mut mouth = lock(mouth);
        let Mouth::Open(playback) = &mut *mouth else {
            return Ok(());
        };
        if pushed < samples.len() {
            pushed += playback.push(&samples[pushed..]);
        } else if !finished {
            playback.finish();
            finished = true;
        }
        if playback.over() {
            return Ok(());
        }
        if playback.heard() > heard {
            heard = playback.heard();
            moved = Instant::now();
        } else if moved.elapsed() > service.config.patience {
            return Err(Trouble::Failed);
        }
    }
}

async fn say(
    service: &Service,
    speaker: &dyn Speaker,
    reply: &Reply,
    mouth: &Mutex<Mouth>,
    report: &Report,
) -> Result<(), Trouble> {
    if reply.text.trim().is_empty() {
        return Ok(());
    }
    let mut response = service.synthesise(reply).await?;
    let mut speech = Speech::new(reply.rate);
    let mut loud = 0;
    let mut arriving = true;
    let mut opened = false;
    let mut finished = false;
    let mut heard = 0;
    let mut words = 0;
    let mut moved = Instant::now();
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            bytes = response.chunk(), if arriving => match bytes {
                Ok(Some(bytes)) => {
                    moved = Instant::now();
                    speech.arrive(&bytes);
                }
                // What came before the line broke is still worth hearing.
                Ok(None) | Err(_) => {
                    arriving = false;
                    speech.end();
                }
            },
            _ = tick.tick() => {}
        }

        if !opened && !speech.samples.is_empty() {
            open(mouth, speaker, reply.rate)?;
            opened = true;
        }
        let mut mouth = lock(mouth);
        let Mouth::Open(playback) = &mut *mouth else {
            if !arriving || moved.elapsed() > service.config.patience {
                return Err(Trouble::Failed);
            }
            continue;
        };
        if !speech.samples.is_empty() {
            let taken = playback.push(&speech.samples);
            speech.samples.drain(..taken);
        } else if !arriving && !finished {
            playback.finish();
            finished = true;
        }
        let now_heard = playback.heard();
        let over = playback.over();
        drop(mouth);

        if now_heard > heard {
            heard = now_heard;
            moved = Instant::now();
        }
        let begun = speech.words_begun(heard);
        if begun > words {
            words = begun;
            report(Input::Spoken(Speaking {
                message: reply.message,
                words,
            }));
        }
        let now_loud = speech.loudness(now_heard);
        if reply.lips && words > 0 && now_loud != loud {
            loud = now_loud;
            report(Input::VoiceLoudness(loud));
        }
        if over {
            return Ok(());
        }
        if moved.elapsed() > service.config.patience {
            return Err(Trouble::Failed);
        }
    }
}

#[derive(Deserialize)]
struct Chunk {
    audio_base64: String,
    alignment: Option<Alignment>,
}

/// When each character of the text as given is spoken.
#[derive(Deserialize)]
struct Alignment {
    characters: Vec<String>,
    character_start_times_seconds: Vec<f64>,
}

/// The reply as far as it has arrived.
struct Speech {
    rate: u32,
    /// The moment being measured.
    moment: Vec<i16>,
    /// How loud each moment is.
    loud: Vec<u8>,
    /// Part of a line.
    text: Vec<u8>,
    /// Half of a sample.
    half: Option<u8>,
    /// Not handed to the speaker yet.
    samples: Vec<i16>,
    arrived: u64,
    /// The second at which each word begins.
    words: Vec<f64>,
    in_word: bool,
    last_start: f64,
}

impl Speech {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            moment: Vec::new(),
            loud: Vec::new(),
            text: Vec::new(),
            half: None,
            samples: Vec::new(),
            arrived: 0,
            words: Vec::new(),
            in_word: false,
            last_start: 0.0,
        }
    }

    fn hear(&mut self, sample: i16) {
        self.samples.push(sample);
        self.arrived += 1;
        self.moment.push(sample);
        if self.moment.len() == moment(self.rate) {
            self.loud.push(loudness(&self.moment));
            self.moment.clear();
        }
    }

    /// How loud it is after `heard` samples.
    fn loudness(&self, heard: u64) -> u8 {
        let at = heard as usize / moment(self.rate);
        self.loud.get(at).copied().unwrap_or(0)
    }

    fn arrive(&mut self, bytes: &[u8]) {
        self.text.extend(bytes);
        while let Some(end) = self.text.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.text.drain(..=end).collect();
            self.take(&line);
        }
    }

    fn end(&mut self) {
        let line = std::mem::take(&mut self.text);
        self.take(&line);
    }

    fn take(&mut self, line: &[u8]) {
        // One page of the documentation calls the stream server-sent events, another plain JSON.
        let line = line.strip_prefix(b"data:").unwrap_or(line);
        let Ok(chunk) = serde_json::from_slice::<Chunk>(line) else {
            return;
        };
        if let Some(alignment) = &chunk.alignment {
            self.align(alignment);
        }
        let Ok(audio) = STANDARD.decode(chunk.audio_base64) else {
            return;
        };
        for byte in audio {
            match self.half.take() {
                Some(low) => self.hear(i16::from_le_bytes([low, byte])),
                None => self.half = Some(byte),
            }
        }
    }

    fn align(&mut self, alignment: &Alignment) {
        let starts = &alignment.character_start_times_seconds;
        // The documentation does not say whether times count from the start of the reply or of
        // the chunk. Times that run backwards can only be the latter.
        let offset = match starts.first() {
            Some(first) if *first < self.last_start => self.arrived as f64 / f64::from(self.rate),
            _ => 0.0,
        };
        for (character, start) in alignment.characters.iter().zip(starts) {
            self.last_start = offset + start;
            let space = character.chars().all(char::is_whitespace);
            if !space && !self.in_word {
                self.words.push(self.last_start);
            }
            self.in_word = !space;
        }
    }

    fn words_begun(&self, heard: u64) -> usize {
        let now = heard as f64 / f64::from(self.rate);
        if heard == 0 {
            return 0;
        }
        self.words.partition_point(|start| *start <= now)
    }
}
