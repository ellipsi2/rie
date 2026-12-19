//! Runs Claude Code, Codex and Antigravity, one session per job, behind one form.

mod acp;
mod child;
mod claude;
mod codex;
mod config;
mod folder;
mod group;
mod protocol;
mod runner;
mod show;
mod worker;

pub use config::{Config, data_dir};
pub use runner::Runner;
pub use worker::Source;
