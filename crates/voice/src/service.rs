//! What hearing and speaking share: the key, the address and the voice.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Response, Url};
use rie_core::{Pick, Voice};
use serde::Deserialize;
use tokio::sync::OnceCell;
use tokio::time::timeout;

use crate::speak::Reply;
use crate::{Config, KeyStore, Trouble, lock};

/// macOS may ask the user whether the app may read the key.
const KEYCHAIN_PATIENCE: Duration = Duration::from_secs(60);

/// Keeps a list that never ends from being asked for forever.
const MOST_PAGES: usize = 50;
const LARGEST_SAMPLE: usize = 20_000_000;

#[derive(Deserialize)]
struct Page {
    voices: Vec<Listed>,
    #[serde(default)]
    has_more: bool,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Listed {
    voice_id: String,
    name: Option<String>,
    preview_url: Option<String>,
    verified_languages: Option<Vec<Language>>,
}

#[derive(Deserialize)]
struct Language {
    language: String,
    preview_url: Option<String>,
}

impl From<Listed> for Voice {
    fn from(voice: Listed) -> Self {
        let korean = voice
            .verified_languages
            .into_iter()
            .flatten()
            .filter(|spoken| spoken.language == "ko")
            .find_map(|spoken| spoken.preview_url);
        Self {
            sample: korean.or(voice.preview_url),
            pick: Pick {
                name: voice.name.unwrap_or_else(|| voice.voice_id.clone()),
                id: voice.voice_id,
            },
        }
    }
}

pub(crate) struct Service {
    pub(crate) config: Config,
    store: Arc<dyn KeyStore>,
    key: Mutex<Option<HeaderValue>>,
    first_voice: OnceCell<String>,
    client: Client,
}

impl Service {
    pub(crate) fn new(config: Config, store: Arc<dyn KeyStore>) -> Self {
        let client = Client::builder()
            // A redirect would carry the key to another host.
            .redirect(Policy::none())
            .connect_timeout(config.patience)
            .build()
            .expect("the system has a TLS library");
        Self {
            config,
            store,
            key: Mutex::new(None),
            first_voice: OnceCell::new(),
            client,
        }
    }

    pub(crate) async fn key(&self) -> Result<HeaderValue, Trouble> {
        if let Some(key) = &*lock(&self.key) {
            return Ok(key.clone());
        }
        let store = self.store.clone();
        let read = tokio::task::spawn_blocking(move || store.read());
        let key = timeout(KEYCHAIN_PATIENCE, read)
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .ok_or(Trouble::NoKey)?;
        let mut key = HeaderValue::from_str(&key).map_err(|_| Trouble::BadKey)?;
        key.set_sensitive(true);
        *lock(&self.key) = Some(key.clone());
        Ok(key)
    }

    /// Passes `trouble` on. A rejected key is read again next time, as the user may replace it.
    pub(crate) fn refused(&self, trouble: Trouble) -> Trouble {
        if trouble == Trouble::BadKey {
            *lock(&self.key) = None;
        }
        trouble
    }

    pub(crate) fn url(&self, path: &[&str]) -> Result<Url, Trouble> {
        let mut url = Url::parse(&self.config.address).map_err(|_| Trouble::Unreachable)?;
        url.path_segments_mut()
            .map_err(|()| Trouble::Unreachable)?
            .pop_if_empty()
            .extend(path);
        Ok(url)
    }

    /// The first voice of the account.
    async fn first_voice(&self) -> Result<String, Trouble> {
        let first = self.first_voice.get_or_try_init(|| async {
            let page = self.voice_page(None).await?;
            let first = page.voices.into_iter().next().ok_or(Trouble::NoVoice)?;
            Ok(first.voice_id)
        });
        first.await.cloned()
    }

    /// All voices of the account, in its own order.
    pub(crate) async fn voices(&self) -> Result<Vec<Voice>, Trouble> {
        let mut all = Vec::new();
        let mut token = None;
        for _ in 0..MOST_PAGES {
            let page = self.voice_page(token.as_deref()).await?;
            all.extend(page.voices.into_iter().map(Voice::from));
            token = page.next_page_token.filter(|_| page.has_more);
            if token.is_none() {
                break;
            }
        }
        if all.is_empty() {
            return Err(Trouble::NoVoice);
        }
        Ok(all)
    }

    async fn voice_page(&self, token: Option<&str>) -> Result<Page, Trouble> {
        let mut url = self.url(&["v2", "voices"])?;
        url.query_pairs_mut()
            .append_pair("page_size", "100")
            .extend_pairs(token.map(|token| ("next_page_token", token)));
        let response = self.send(self.client.get(url)).await?;
        timeout(self.config.patience, response.json())
            .await
            .map_err(|_| Trouble::Unreachable)?
            .map_err(|_| Trouble::Failed)
    }

    /// Fetches a recording. It can lie on any host, so the key stays here.
    pub(crate) async fn sample(&self, url: &str) -> Result<Vec<u8>, Trouble> {
        let url = Url::parse(url).map_err(|_| Trouble::Failed)?;
        if url.scheme() != "https" && !self.config.address.starts_with("http://") {
            return Err(Trouble::Failed);
        }
        let fetching = async {
            let mut response = self.client.get(url).send().await.ok()?;
            let mut bytes = Vec::new();
            while let Some(more) = response.chunk().await.ok()? {
                bytes.extend(more);
                if bytes.len() > LARGEST_SAMPLE {
                    return None;
                }
            }
            response.status().is_success().then_some(bytes)
        };
        timeout(self.config.patience, fetching)
            .await
            .ok()
            .flatten()
            .ok_or(Trouble::Failed)
    }

    /// Asks for `text` as a stream of JSON lines, each with some sound and its timing.
    pub(crate) async fn synthesise(&self, reply: &Reply) -> Result<Response, Trouble> {
        let voice = match &reply.voice {
            Some(voice) => voice.clone(),
            None => self.first_voice().await?,
        };
        let mut url = self.url(&["v1", "text-to-speech", &voice, "stream", "with-timestamps"])?;
        url.query_pairs_mut()
            .append_pair("output_format", &format!("pcm_{}", reply.rate));
        self.send(self.client.post(url).json(&serde_json::json!({
            "text": reply.text,
            "model_id": reply.model,
            "language_code": "ko",
        })))
        .await
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, Trouble> {
        let request = request.header("xi-api-key", self.key().await?);
        let response = timeout(self.config.patience, request.send())
            .await
            .map_err(|_| Trouble::Unreachable)?
            .map_err(|_| Trouble::Unreachable)?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(self.refused(Trouble::from_status(response.status().as_u16())))
        }
    }
}
