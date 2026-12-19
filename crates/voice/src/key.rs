#[cfg(not(windows))]
use security_framework::passwords::{PasswordOptions, generic_password};

/// Where the ElevenLabs key is kept. Reading may block on a question from macOS.
pub trait KeyStore: Send + Sync {
    fn read(&self) -> Option<String>;
}

/// What the key is kept as, and for which account.
const NAME: &str = "rie-bot-elevenlabs";
#[cfg(not(windows))]
const ACCOUNT: &str = "elevenlabs";

/// The login Keychain of a Mac, or the Credential Manager of Windows.
pub struct Keychain;

impl KeyStore for Keychain {
    fn read(&self) -> Option<String> {
        let key = secret(NAME)?;
        let key = key.trim();
        (!key.is_empty()).then(|| key.to_owned())
    }
}

#[cfg(not(windows))]
fn secret(name: &str) -> Option<String> {
    let item = PasswordOptions::new_generic_password(name, ACCOUNT);
    String::from_utf8(generic_password(item).ok()?).ok()
}

#[cfg(windows)]
fn secret(name: &str) -> Option<String> {
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
    };

    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: The name ends in a zero, and `found` is written only on success.
    if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
        return None;
    }
    // SAFETY: On success `found` is one credential, which stays until it is freed below. An
    // empty secret may have no address.
    let bytes = unsafe {
        let (start, length) = ((*found).CredentialBlob, (*found).CredentialBlobSize);
        let bytes = match start.is_null() {
            true => Vec::new(),
            false => std::slice::from_raw_parts(start, length as usize).to_vec(),
        };
        CredFree(found.cast());
        bytes
    };
    written(&bytes)
}

/// Windows itself keeps what is typed as UTF-16. Other programs may keep it as UTF-8, where no
/// key has a zero in it.
#[cfg(windows)]
fn written(bytes: &[u8]) -> Option<String> {
    if !bytes.contains(&0) {
        return String::from_utf8(bytes.to_vec()).ok();
    }
    let pairs = bytes.as_chunks().0;
    let units = pairs.iter().map(|pair| u16::from_le_bytes(*pair));
    String::from_utf16(&units.collect::<Vec<_>>()).ok()
}

#[cfg(all(test, windows))]
mod tests {
    use std::process::Command;

    use super::*;

    /// Kept the way the README says to.
    #[test]
    fn a_key_kept_by_windows_is_read_back() {
        let name = format!("rie-bot-test-{}", std::process::id());
        let cmdkey = |args: &[String]| Command::new("cmdkey").args(args).output().unwrap().status;
        assert_eq!(secret(&name), None);
        let kept = [
            format!("/generic:{name}"),
            "/user:t".into(),
            "/pass:sk_0aZ".into(),
        ];
        assert!(cmdkey(&kept).success());
        let read = secret(&name);
        assert!(cmdkey(&[format!("/delete:{name}")]).success());
        assert_eq!(read.as_deref(), Some("sk_0aZ"));
        assert_eq!(written(b"sk_0aZ").as_deref(), Some("sk_0aZ"));
    }
}
