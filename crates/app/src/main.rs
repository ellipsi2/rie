use rie_app::{Outside, Settings};

fn main() {
    rie_app::run(|report| Box::new(Outside::new(Settings::of_this_mac(), report)));
}
