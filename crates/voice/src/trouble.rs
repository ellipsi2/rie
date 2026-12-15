/// Why hearing or speaking did not work. Carries no detail from outside, so nothing secret
/// can end up in a sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoKey,
    BadKey,
    NoCredit,
    Terms,
    Busy,
    Unreachable,
    /// The service answered with something unusable, or not in time.
    Failed,
    /// The button came up before anything could be said.
    TooShort,
    /// The microphone gave no sound.
    Silent,
    /// There was sound, but no words were found in it.
    NoWords,
    NoVoice,
    NoMicrophone,
    /// The microphone the user picked is not connected.
    MicrophoneGone,
    MicrophoneRefused,
    NoSpeaker,
}

impl Trouble {
    pub fn sentence(self) -> &'static str {
        match self {
            Trouble::NoKey => "ElevenLabs 키를 찾지 못했어요.",
            Trouble::BadKey => "ElevenLabs 키가 맞지 않아요.",
            Trouble::NoCredit => "ElevenLabs 사용량을 다 썼어요.",
            Trouble::Terms => "ElevenLabs에서 약관에 동의해 주세요.",
            Trouble::Busy => "ElevenLabs가 붐벼요. 조금 뒤에 다시 말해 주세요.",
            Trouble::Unreachable => "ElevenLabs에 연결하지 못했어요.",
            Trouble::Failed => "말을 받아 적지 못했어요. 다시 말해 주세요.",
            Trouble::TooShort => "마이크 버튼을 누르고 있는 동안 말해 주세요.",
            Trouble::Silent => "마이크에서 소리가 들어오지 않았어요.",
            Trouble::NoWords => "말을 알아듣지 못했어요. 다시 말해 주세요.",
            Trouble::NoVoice => "ElevenLabs에 쓸 목소리가 없어요.",
            Trouble::NoMicrophone => "마이크를 켜지 못했어요.",
            Trouble::MicrophoneGone => "설정에서 고른 마이크가 연결되어 있지 않아요.",
            Trouble::MicrophoneRefused => "시스템 설정에서 마이크를 허용해 주세요.",
            Trouble::NoSpeaker => "스피커를 켜지 못했어요.",
        }
    }

    /// The sentence when it was the reading aloud that failed.
    pub(crate) fn silence(self) -> &'static str {
        match self {
            Trouble::Failed => "소리 내어 읽지 못했어요.",
            Trouble::Busy => "ElevenLabs가 붐벼서 소리 내어 읽지 못했어요.",
            other => other.sentence(),
        }
    }

    /// The sentence when it was the list of voices that did not come.
    pub(crate) fn no_list(self) -> &'static str {
        match self {
            Trouble::Failed => "목소리를 불러오지 못했어요.",
            Trouble::Busy => "ElevenLabs가 붐벼요.",
            other => other.sentence(),
        }
    }

    /// The sentence when it was a sample that did not play.
    pub(crate) fn no_sample(self) -> &'static str {
        match self {
            Trouble::Failed => "들려주지 못했어요.",
            other => other.sentence(),
        }
    }

    pub(crate) fn from_status(status: u16) -> Self {
        match status {
            401 | 403 => Trouble::BadKey,
            402 => Trouble::NoCredit,
            429 | 503 => Trouble::Busy,
            _ => Trouble::Failed,
        }
    }
}
