//! Every choice that trades quality, speed and cost against each other. All of them are in one
//! table, which the settings page shows as it is, so none can be made out of the user's sight.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Knob {
    Names,
    Language,
    MicInput,
    MicRate,
    Denoise,
    Cut,
    SpeechModel,
    SpeechRate,
    Lips,
    Model,
    Effort,
    Wait,
    Talk,
    Length,
    Report,
    Say,
    Projects,
    Learn,
    Autonomy,
    Changes,
}

/// The value as it is saved and used, and its name on the screen.
pub type Choice = (&'static str, &'static str);

struct Row {
    knob: Knob,
    id: &'static str,
    name: &'static str,
    /// What holds until the user picks something else.
    usual: &'static str,
    choices: &'static [Choice],
}

const ON: &str = "on";
const OFF: &str = "off";
const ALL: &str = "all";

const fn row(
    knob: Knob,
    id: &'static str,
    name: &'static str,
    usual: &'static str,
    choices: &'static [Choice],
) -> Row {
    Row {
        knob,
        id,
        name,
        usual,
        choices,
    }
}

/// In the order of [`Knob`].
const TABLE: &[Row] = &[
    row(
        Knob::Names,
        "names",
        "도구 이름 알려 주기",
        ON,
        &[(ON, "켜기"), (OFF, "끄기")],
    ),
    row(
        Knob::Language,
        "language",
        "말하는 언어",
        "ko+en",
        &[
            ("ko+en", "한국어와 영어"),
            ("ko", "한국어"),
            ("en", "영어"),
            ("any", "자동"),
        ],
    ),
    row(
        Knob::MicInput,
        "mic_input",
        "마이크 입력",
        ALL,
        &[
            (ALL, "모두 합치기"),
            ("1", "1번"),
            ("2", "2번"),
            ("3", "3번"),
            ("4", "4번"),
        ],
    ),
    row(
        Knob::MicRate,
        "mic_rate",
        "마이크 음질",
        "48000",
        &[
            ("16000", "16 kHz"),
            ("24000", "24 kHz"),
            ("48000", "48 kHz"),
        ],
    ),
    row(
        Knob::Denoise,
        "denoise",
        "잡음 줄이기",
        ON,
        &[(ON, "켜기"), (OFF, "끄기")],
    ),
    row(
        Knob::Cut,
        "cut",
        "긴 말 나누기",
        "20",
        &[("10", "10초부터"), ("20", "20초부터"), ("30", "30초부터")],
    ),
    row(
        Knob::SpeechModel,
        "speech_model",
        "음성 모델",
        "eleven_v4",
        &[
            ("eleven_v4", "Eleven v4"),
            ("eleven_v4_turbo", "Eleven v4 Turbo"),
        ],
    ),
    row(
        Knob::SpeechRate,
        "speech_rate",
        "음질",
        "48000",
        &[("24000", "24 kHz"), ("48000", "48 kHz")],
    ),
    row(
        Knob::Lips,
        "lips",
        "rie 입 움직임",
        ON,
        &[(ON, "목소리에 맞추기"), (OFF, "끄기")],
    ),
    row(
        Knob::Model,
        "model",
        "모델",
        "opus",
        &[
            ("fable", "Fable"),
            ("opus", "Opus"),
            ("sonnet", "Sonnet"),
            ("haiku", "Haiku"),
        ],
    ),
    row(
        Knob::Effort,
        "effort",
        "생각 깊이",
        "high",
        &[
            ("low", "low"),
            ("medium", "medium"),
            ("high", "high"),
            ("xhigh", "xhigh"),
            ("max", "max"),
        ],
    ),
    row(
        Knob::Wait,
        "wait",
        "최대 생각 시간",
        "300",
        &[
            ("60", "1분"),
            ("300", "5분"),
            ("600", "10분"),
            ("1800", "30분"),
        ],
    ),
    row(
        Knob::Talk,
        "talk",
        "기억하는 대화",
        "100",
        &[
            ("20", "20개"),
            ("100", "100개"),
            ("500", "500개"),
            (ALL, "전부"),
        ],
    ),
    row(
        Knob::Length,
        "length",
        "읽는 글 길이",
        ALL,
        &[("600", "600자"), ("4000", "4,000자"), (ALL, "전부")],
    ),
    row(
        Knob::Report,
        "report",
        "작업마다 읽는 말",
        "10",
        &[("1", "마지막 하나"), ("10", "최근 10개"), (ALL, "전부")],
    ),
    row(
        Knob::Say,
        "say",
        "대답 길이",
        "short",
        &[("short", "짧게"), ("medium", "보통"), ("long", "자세히")],
    ),
    row(
        Knob::Projects,
        "projects",
        "아는 프로젝트",
        ALL,
        &[("40", "최근 40개"), (ALL, "전부")],
    ),
    row(
        Knob::Learn,
        "learn",
        "고친 일에서 배우기",
        ON,
        &[(ON, "켜기"), (OFF, "끄기")],
    ),
    row(
        Knob::Autonomy,
        "autonomy",
        "자율 진행 한도",
        "10",
        &[(OFF, "끄기"), ("5", "5번"), ("10", "10번"), ("20", "20번")],
    ),
    row(
        Knob::Changes,
        "changes",
        "커밋하지 않은 변경",
        "take",
        &[("take", "가져가기"), ("leave", "두고 가기")],
    ),
];

impl Knob {
    /// As the settings page groups them.
    pub const GROUPS: [(&'static str, &'static [Knob]); 4] = [
        (
            "듣기",
            &[
                Knob::Names,
                Knob::Language,
                Knob::MicInput,
                Knob::MicRate,
                Knob::Denoise,
                Knob::Cut,
            ],
        ),
        ("말하기", &[Knob::SpeechModel, Knob::SpeechRate, Knob::Lips]),
        (
            "두뇌",
            &[
                Knob::Model,
                Knob::Effort,
                Knob::Wait,
                Knob::Talk,
                Knob::Length,
                Knob::Report,
                Knob::Say,
                Knob::Projects,
                Knob::Learn,
                Knob::Autonomy,
            ],
        ),
        ("작업 폴더", &[Knob::Changes]),
    ];

    fn row(self) -> &'static Row {
        &TABLE[self as usize]
    }

    pub fn id(self) -> &'static str {
        self.row().id
    }

    pub fn name(self) -> &'static str {
        self.row().name
    }

    pub fn choices(self) -> &'static [Choice] {
        self.row().choices
    }
}

/// What the user picked. Only values from the table can be in here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, String>", into = "BTreeMap<String, String>")]
pub struct Tuning(BTreeMap<Knob, &'static str>);

impl Tuning {
    pub fn get(&self, knob: Knob) -> &'static str {
        self.0.get(&knob).copied().unwrap_or(knob.row().usual)
    }

    /// `None` means there is no limit.
    pub fn number(&self, knob: Knob) -> Option<usize> {
        self.get(knob).parse().ok()
    }

    pub fn is_on(&self, knob: Knob) -> bool {
        self.get(knob) == ON
    }

    /// Ignores a value the table does not offer.
    pub fn set(&mut self, knob: Knob, value: &str) {
        if let Some((value, _)) = knob.choices().iter().find(|(v, _)| *v == value) {
            self.0.insert(knob, value);
        }
    }
}

impl From<BTreeMap<String, String>> for Tuning {
    fn from(saved: BTreeMap<String, String>) -> Self {
        let mut tuning = Self::default();
        for row in TABLE {
            if let Some(value) = saved.get(row.id) {
                tuning.set(row.knob, value);
            }
        }
        tuning
    }
}

impl From<Tuning> for BTreeMap<String, String> {
    fn from(tuning: Tuning) -> Self {
        let pairs = tuning.0.into_iter();
        pairs
            .map(|(knob, value)| (knob.id().into(), value.into()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_is_in_its_place_offers_what_it_starts_with_and_is_shown_once() {
        for (at, row) in TABLE.iter().enumerate() {
            assert_eq!(row.knob as usize, at, "{}", row.id);
            assert!(row.choices.iter().any(|(v, _)| *v == row.usual));
        }
        let mut shown: Vec<_> = Knob::GROUPS.iter().flat_map(|(_, all)| *all).collect();
        shown.sort();
        shown.dedup();
        assert_eq!(shown.len(), TABLE.len());
    }

    #[test]
    fn what_was_picked_is_saved_and_what_is_unknown_is_dropped() {
        let mut tuning = Tuning::default();
        tuning.set(Knob::Model, "sonnet");
        tuning.set(Knob::Model, "nonsense");
        let saved = serde_json::to_string(&tuning).unwrap();
        assert_eq!(saved, r#"{"model":"sonnet"}"#);
        assert_eq!(serde_json::from_str::<Tuning>(&saved).unwrap(), tuning);
        let old = r#"{"model":"gone","other":"x","talk":"all"}"#;
        let read: Tuning = serde_json::from_str(old).unwrap();
        assert_eq!(read.get(Knob::Model), "opus");
        assert_eq!(read.number(Knob::Talk), None);
    }
}
