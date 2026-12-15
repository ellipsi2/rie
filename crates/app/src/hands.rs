use rie_core::{Effect, State};

/// Carries out what the window asks for. Runs on the UI thread, so anything slow belongs on
/// another thread, which answers through [`rie_core::Report`]. [`Effect::Save`] never gets
/// here: the window saves its own state.
pub trait Hands {
    fn act(&mut self, effect: Effect, state: &State);
}

/// Does nothing.
pub struct Unplugged;

impl Hands for Unplugged {
    fn act(&mut self, _: Effect, _: &State) {}
}
