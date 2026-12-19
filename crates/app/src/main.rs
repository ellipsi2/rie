// Without it Windows opens a console next to the window. A debug build keeps the console for
// `--snap` and `--tree`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rie_app::{Outside, Settings};

fn main() {
    rie_app::run(|report| Box::new(Outside::new(Settings::of_this_computer(), report)));
}
