//! What the app knows and how it changes. No input or output happens here:
//! [`State::update`] takes one [`Input`] and returns the [`Effect`]s to carry out.

mod model;
mod tuning;
mod update;

pub use model::*;
pub use tuning::{Choice, Knob, Tuning};
pub use update::{Effect, Input, ask_line};
