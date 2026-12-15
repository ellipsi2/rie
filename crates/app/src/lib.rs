//! The rie-bot window.

#![forbid(unsafe_code)]

mod composer;
mod fake;
mod hands;
mod message;
mod outside;
mod pixels;
mod room;
mod scenes;
mod settings;
mod side;
mod store;
mod theme;
mod window;

pub use fake::FakeHands;
pub use hands::{Hands, Unplugged};
pub use outside::{Outside, Settings};
pub use scenes::SCENES;
pub use store::Store;
pub use window::{Ui, app, run};
