use rie_core::{Microphones, Pick};
use rune_media::{
    AudioInputConfig, AudioInputError, AudioInputStream, AudioOutput, AudioOutputSpec,
    AudioOutputState, MicPermission, Recorder, SampleFormat, list_audio_input_devices,
};

use crate::Trouble;

/// Takes mono samples at the rate asked for from any thread.
pub type Sink = Box<dyn Fn(&[i16]) + Send + Sync>;

/// Which sound to take from a microphone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The id of the microphone, or `None` for the one the system is set to.
    pub id: Option<String>,
    /// Samples a second.
    pub rate: u32,
    /// The input of the device to listen to, counted from 1, or `None` for all together.
    pub input: Option<usize>,
}

/// A device that stays open until this is dropped.
pub trait Open {}

pub trait Microphone: Send + Sync {
    /// The microphones connected now. Looking does not open one.
    fn list(&self) -> Microphones;
    fn open(&self, ask: &Ask, sink: Sink) -> Result<Box<dyn Open>, Trouble>;
}

pub trait Speaker: Send + Sync {
    /// Gets ready to play mono samples, `rate` of them a second.
    fn open(&self, rate: u32) -> Result<Box<dyn Playback>, Trouble>;
}

/// One reply coming out of the speaker. Dropping it silences it at once.
pub trait Playback: Send {
    /// Takes as many samples as fit and says how many, without blocking.
    fn push(&mut self, samples: &[i16]) -> usize;
    /// No more samples will come.
    fn finish(&mut self);
    /// How many samples have come out of the speaker.
    fn heard(&self) -> u64;
    /// Whether everything was played or the device is gone.
    fn over(&self) -> bool;
}

pub struct SystemMicrophone;

struct Recording(AudioInputStream);

impl Open for Recording {}

impl Drop for Recording {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Microphone for SystemMicrophone {
    fn list(&self) -> Microphones {
        let devices = list_audio_input_devices();
        Microphones {
            usual: devices
                .iter()
                .find(|d| d.is_default())
                .map(|d| d.name().to_owned()),
            all: devices
                .into_iter()
                .map(|d| Pick {
                    id: d.id,
                    name: d.name,
                })
                .collect(),
        }
    }

    fn open(&self, ask: &Ask, sink: Sink) -> Result<Box<dyn Open>, Trouble> {
        let id = ask.id.as_deref();
        let input = ask.input;
        // A refused microphone opens fine and delivers silence, so ask first.
        if matches!(
            Recorder::permission(),
            MicPermission::Denied | MicPermission::Restricted
        ) {
            return Err(Trouble::MicrophoneRefused);
        }
        // Asked for one channel, macOS gives the first input and drops the others, and on an
        // audio interface the microphone can be plugged into any of them.
        let channels = list_audio_input_devices()
            .iter()
            .find(|d| id.map_or(d.is_default(), |id| d.id() == id))
            .map_or(1, |d| d.channels());
        let mut config = AudioInputConfig::new(ask.rate, channels)
            .on_samples(move |samples| sink(&mono(samples, usize::from(channels), input)));
        if let Some(id) = id {
            config = config.device_id(id);
        }
        match AudioInputStream::open(config) {
            Ok(stream) => Ok(Box::new(Recording(stream))),
            Err(AudioInputError::PermissionDenied(_)) => Err(Trouble::MicrophoneRefused),
            Err(AudioInputError::DeviceNotFound(_)) if id.is_some() => Err(Trouble::MicrophoneGone),
            Err(_) => Err(Trouble::NoMicrophone),
        }
    }
}

/// Takes one input, or adds them all up, so that a voice on one of them keeps its loudness.
/// A device without the input asked for, such as one plugged in later, is heard whole.
fn mono(samples: &[f32], channels: usize, input: Option<usize>) -> Vec<i16> {
    let only = input.filter(|input| (1..=channels).contains(input));
    samples
        .chunks_exact(channels)
        .map(|inputs| {
            let sum: f32 = match only {
                Some(input) => inputs[input - 1],
                None => inputs.iter().sum(),
            };
            (sum.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
        })
        .collect()
}

pub struct SystemSpeaker;

struct Playing(AudioOutput);

impl Speaker for SystemSpeaker {
    fn open(&self, rate: u32) -> Result<Box<dyn Playback>, Trouble> {
        let output = AudioOutput::open(spec(rate)).map_err(|_| Trouble::NoSpeaker)?;
        Ok(Box::new(Playing(output)))
    }
}

fn spec(rate: u32) -> AudioOutputSpec {
    AudioOutputSpec::new(SampleFormat::I16, rate, 1)
        .app_name("rie")
        .stream_name("rie")
}

impl Playback for Playing {
    fn push(&mut self, samples: &[i16]) -> usize {
        let taken = self.0.push_i16(samples).unwrap_or(0);
        if taken > 0 {
            self.0.play();
        }
        taken
    }

    fn finish(&mut self) {
        self.0.finish();
    }

    fn heard(&self) -> u64 {
        self.0.heard_frames()
    }

    fn over(&self) -> bool {
        matches!(
            self.0.state(),
            AudioOutputState::Ended | AudioOutputState::DeviceLost(_)
        )
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    const RATE: u32 = 48_000;

    #[test]
    fn a_voice_on_any_input_is_heard() {
        assert_eq!(mono(&[0.5, 0.0, 0.5, 0.0], 2, None), [16_383, 16_383]);
        assert_eq!(mono(&[0.0, 0.5, 0.0, 0.5], 2, None), [16_383, 16_383]);
        assert_eq!(mono(&[0.5, -0.5], 1, None), [16_383, -16_383]);
        assert_eq!(mono(&[0.9, 0.9], 2, None), [i16::MAX]);
        assert_eq!(mono(&[0.5, 0.1], 2, Some(1)), [16_383]);
        assert_eq!(mono(&[0.1, 0.5], 2, Some(2)), [16_383]);
        assert_eq!(mono(&[0.5], 1, Some(2)), [16_383], "there is no second one");
    }

    /// The silent output keeps time like a speaker but opens no device.
    #[test]
    fn a_reply_longer_than_the_buffer_is_heard_to_its_end() {
        let mut playback = Playing(AudioOutput::open_silent(spec(RATE)).unwrap());
        let mut left = vec![1i16; RATE as usize * 3];
        let start = Instant::now();
        while !left.is_empty() {
            let taken = playback.push(&left);
            left.drain(..taken);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!playback.over());
        let halfway = playback.heard();
        playback.finish();
        while !playback.over() {
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(halfway < playback.heard());
        assert_eq!(playback.heard(), u64::from(RATE) * 3);
        assert!(start.elapsed() > Duration::from_millis(2_500));
    }
}
