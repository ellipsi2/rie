use security_framework::passwords::{PasswordOptions, generic_password};

/// Where the ElevenLabs key is kept. Reading may block on a question from macOS.
pub trait KeyStore: Send + Sync {
    fn read(&self) -> Option<String>;
}

/// The login Keychain of this Mac.
pub struct Keychain;

impl KeyStore for Keychain {
    fn read(&self) -> Option<String> {
        let item = PasswordOptions::new_generic_password("rie-bot-elevenlabs", "elevenlabs");
        let key = String::from_utf8(generic_password(item).ok()?).ok()?;
        let key = key.trim();
        (!key.is_empty()).then(|| key.to_owned())
    }
}
