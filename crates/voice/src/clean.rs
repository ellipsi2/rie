//! Takes the noise out of what was recorded before any of it is sent.

use std::f32::consts::PI;

use nnnoiseless::DenoiseState;

/// The only rate the denoiser works at, in samples a second.
pub(crate) const RATE: u32 = 48_000;

const FRAME: usize = DenoiseState::FRAME_SIZE;

/// One press. Gives back as much sound as it was given, at the rate asked for.
pub(crate) struct Cleaner {
    denoiser: Box<DenoiseState<'static>>,
    /// Less than a frame.
    waiting: Vec<f32>,
    /// The denoiser answers one frame late, so the first answer holds nothing.
    begun: bool,
    /// Samples taken in and not given back yet.
    owed: usize,
    thinner: Thinner,
}

impl Cleaner {
    /// `rate` must divide [`RATE`].
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            denoiser: DenoiseState::new(),
            waiting: Vec::new(),
            begun: false,
            owed: 0,
            thinner: Thinner::new((RATE / rate) as usize),
        }
    }

    pub(crate) fn clean(&mut self, samples: &[i16]) -> Vec<i16> {
        self.owed += samples.len();
        self.waiting.extend(samples.iter().map(|s| f32::from(*s)));
        let clean = self.frames();
        self.owed -= clean.len();
        whole(self.thinner.thin(&clean))
    }

    /// What is still inside once the button is up.
    pub(crate) fn rest(&mut self) -> Vec<i16> {
        self.waiting.resize(2 * FRAME, 0.0);
        let mut clean = self.frames();
        clean.truncate(std::mem::take(&mut self.owed));
        let mut thin = self.thinner.thin(&clean);
        thin.extend(self.thinner.rest());
        whole(thin)
    }

    fn frames(&mut self) -> Vec<f32> {
        let mut clean = Vec::new();
        let mut frame = [0.0; FRAME];
        let ready = self.waiting.len() / FRAME * FRAME;
        for noisy in self.waiting[..ready].as_chunks::<FRAME>().0 {
            self.denoiser.process_frame(&mut frame, noisy);
            if self.begun {
                clean.extend(frame);
            }
            self.begun = true;
        }
        self.waiting.drain(..ready);
        clean
    }
}

fn whole(samples: Vec<f32>) -> Vec<i16> {
    samples.into_iter().map(|s| s as i16).collect()
}

/// Keeps one sample of every `step`, without what the lower rate cannot hold.
struct Thinner {
    step: usize,
    /// A low pass, as long on both sides of its middle.
    filter: Vec<f32>,
    waiting: Vec<f32>,
}

impl Thinner {
    fn new(step: usize) -> Self {
        let side = if step == 1 { 0 } else { 16 * step };
        let cutoff = 0.9 / step as f32;
        let mut filter: Vec<f32> = (0..=2 * side)
            .map(|at| {
                let x = at as f32 - side as f32;
                let wave = if x == 0.0 {
                    1.0
                } else {
                    (PI * cutoff * x).sin() / (PI * cutoff * x)
                };
                wave * (0.54 + 0.46 * (PI * x / side.max(1) as f32).cos())
            })
            .collect();
        let sum: f32 = filter.iter().sum();
        filter.iter_mut().for_each(|f| *f /= sum);
        Self {
            step,
            filter,
            waiting: vec![0.0; side],
        }
    }

    fn thin(&mut self, samples: &[f32]) -> Vec<f32> {
        self.waiting.extend(samples);
        let thin: Vec<f32> = self
            .waiting
            .windows(self.filter.len())
            .step_by(self.step)
            .map(|near| near.iter().zip(&self.filter).map(|(s, f)| s * f).sum())
            .collect();
        self.waiting.drain(..thin.len() * self.step);
        thin
    }

    fn rest(&mut self) -> Vec<f32> {
        self.thin(&vec![0.0; self.filter.len() / 2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, pitch: f32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|at| (2.0 * PI * pitch * at as f32 / rate as f32).sin() * 8_000.0)
            .collect()
    }

    #[test]
    fn as_much_comes_out_as_went_in_however_it_arrives() {
        for (rate, step) in [(48_000, 1), (24_000, 2), (16_000, 3)] {
            for (length, piece) in [(0, 1), (1, 1), (479, 100), (480, 480), (10_007, 441)] {
                let mut cleaner = Cleaner::new(rate);
                let mut out = Vec::new();
                for samples in vec![500; length].chunks(piece) {
                    out.extend(cleaner.clean(samples));
                }
                out.extend(cleaner.rest());
                assert_eq!(out.len(), length.div_ceil(step), "{length} at {rate}");
            }
        }
    }

    #[test]
    fn a_lower_rate_keeps_the_voice_in_time_and_drops_what_it_cannot_hold() {
        let thin = |pitch| {
            let mut thinner = Thinner::new(3);
            let mut out = thinner.thin(&tone(RATE, pitch, 4_800));
            out.extend(thinner.rest());
            out
        };
        let middle = 200..1_400;
        for (heard, meant) in thin(1_000.0)[middle.clone()]
            .iter()
            .zip(&tone(16_000, 1_000.0, 1_600)[middle.clone()])
        {
            assert!((heard - meant).abs() < 80.0, "{heard} {meant}");
        }
        assert!(thin(12_000.0)[middle].iter().all(|s| s.abs() < 80.0));
    }
}
