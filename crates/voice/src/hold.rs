//! One press of the microphone button.
//!
//! `mic_only_while_held` rests on one slot: samples pass only while `open` holds the sender,
//! and [`Hold::release`] empties it under the same lock the samples pass through. The device
//! itself is closed by the thread that opened it, as soon as the slot is empty.

use std::sync::{Arc, Mutex, mpsc};

use tokio::sync::{mpsc::UnboundedReceiver, mpsc::UnboundedSender, mpsc::unbounded_channel, watch};

use rie_core::{Input, Report};

use crate::{Ask, Microphone, Sink, Trouble, lock};

/// How many samples one reported loudness covers.
pub(crate) fn moment(rate: u32) -> usize {
    rate as usize * 6 / 100
}

/// Samples in the order they were recorded. The channel closes when the button comes up.
pub(crate) type Sounds = UnboundedReceiver<Result<Vec<i16>, Trouble>>;

struct Open {
    samples: UnboundedSender<Result<Vec<i16>, Trouble>>,
    /// The moment being measured.
    moment: Vec<i16>,
    /// How long a moment is.
    length: usize,
    report: Report,
    /// Dropping this tells the device's thread to close the device.
    _device: mpsc::Sender<()>,
}

#[derive(Clone)]
pub(crate) struct Hold {
    open: Arc<Mutex<Option<Open>>>,
    listening: watch::Sender<bool>,
}

impl Hold {
    pub(crate) fn begin(
        microphone: Arc<dyn Microphone>,
        ask: Ask,
        listening: watch::Sender<bool>,
        report: Report,
    ) -> (Self, Sounds) {
        let (samples, sounds) = unbounded_channel();
        let (device, released) = mpsc::channel();
        let hold = Self {
            open: Arc::new(Mutex::new(Some(Open {
                samples,
                moment: Vec::new(),
                length: moment(ask.rate),
                report,
                _device: device,
            }))),
            listening,
        };
        hold.listening.send_replace(true);

        // Opening can take long, so it must not hold up the caller.
        let opener = hold.clone();
        std::thread::spawn(move || opener.record(&*microphone, &ask, &released));
        (hold, sounds)
    }

    /// Closes the microphone. Doing it twice is harmless.
    pub(crate) fn release(&self) {
        let mut open = lock(&self.open);
        if open.take().is_some() {
            self.listening.send_replace(false);
        }
    }

    fn record(&self, microphone: &dyn Microphone, ask: &Ask, released: &mpsc::Receiver<()>) {
        if lock(&self.open).is_none() {
            return;
        }
        let open = self.open.clone();
        let sink: Sink = Box::new(move |samples| pass(&open, Ok(samples.to_vec())));
        match microphone.open(ask, sink) {
            Ok(_device) => {
                // Nothing is ever sent; this waits for the other end to go away.
                let _ = released.recv();
            }
            Err(trouble) => pass(&self.open, Err(trouble)),
        }
    }
}

fn pass(open: &Mutex<Option<Open>>, sound: Result<Vec<i16>, Trouble>) {
    if let Some(open) = &mut *lock(open) {
        if let Ok(samples) = &sound {
            open.measure(samples);
        }
        let _ = open.samples.send(sound);
    }
}

impl Open {
    fn measure(&mut self, samples: &[i16]) {
        self.moment.extend(samples);
        while self.moment.len() >= self.length {
            let rest = self.moment.split_off(self.length);
            let moment = std::mem::replace(&mut self.moment, rest);
            (self.report)(Input::Loudness(loudness(&moment)));
        }
    }
}

/// Hearing goes by ratios, so this counts decibels: 0 at -60 and 255 at -15 of full scale.
pub(crate) fn loudness(samples: &[i16]) -> u8 {
    let square = |s: &i16| (f32::from(*s) / 32_768.0).powi(2);
    let mean = samples.iter().map(square).sum::<f32>() / samples.len() as f32;
    let decibels = 10.0 * mean.max(1e-10).log10();
    ((decibels + 60.0) / 45.0 * 255.0).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::loudness;

    #[test]
    fn louder_sound_measures_higher() {
        let tone = |height: i16| [height, -height].repeat(480);
        assert_eq!(loudness(&tone(0)), 0);
        assert_eq!(loudness(&tone(20)), 0, "the hiss of an empty input");
        let quiet = loudness(&tone(330));
        let normal = loudness(&tone(1_900));
        assert!((90..140).contains(&quiet), "{quiet}");
        assert!((180..225).contains(&normal), "{normal}");
        assert_eq!(loudness(&tone(20_000)), 255);
    }
}
