mod fake;

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use fake::{Manner, World, eventually, query};
use rie_core::{Input, Knob};

const PIECE: [i16; 1_600] = [7; 1_600];

fn too_short() -> Input {
    Input::HearingFailed("마이크 버튼을 누르고 있는 동안 말해 주세요.".into())
}

fn failed(sentence: &str) -> Vec<Input> {
    vec![Input::HearingFailed(sentence.into())]
}

#[test]
fn mic_only_while_held() {
    let world = World::new(Manner {
        commits: vec!["안녕"],
        ..Manner::default()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        world.mic.opened.load(SeqCst),
        0,
        "closed until the button is down"
    );
    assert_eq!(world.seen.lock().unwrap().lines, 0);

    world.hold();
    for _ in 0..10 {
        world.mic.hears(&[1; 1_600]);
    }
    world.voice().finish_listening();
    world.mic.hears(&[9; 1_600]);
    eventually("the microphone closes", || !world.mic.is_open.load(SeqCst));
    world.mic.hears(&[9; 1_600]);

    world.until_heard();
    world.mic.hears(&[9; 1_600]);
    world.nothing_more();
    assert_eq!(world.seen.lock().unwrap().samples, [1; 16_000]);
    assert_eq!(world.mic.opened.load(SeqCst), 1);
}

#[test]
fn a_press_shorter_than_opening_the_device_keeps_nothing() {
    let world = World::new(Manner::default());
    *world.mic.slow.lock().unwrap() = Duration::from_millis(100);
    world.voice().start_listening(None, &fake::listening());
    eventually("the device is asked", || world.mic.opened.load(SeqCst) == 1);
    world.voice().finish_listening();
    assert_eq!(world.next(), too_short());
    std::thread::sleep(Duration::from_millis(120));
    eventually("the late device closes", || !world.mic.is_open.load(SeqCst));
    world.mic.hears(&PIECE);
    world.nothing_more();
    assert!(world.seen.lock().unwrap().samples.is_empty());
}

#[test]
fn the_microphone_closes_when_the_session_dies_under_a_held_button() {
    let world = World::new(Manner {
        drop_after: Some(1),
        ..Manner::default()
    });
    world.hold();
    world.mic.hears(&PIECE);
    assert_eq!(
        world.until_heard(),
        failed("ElevenLabs에 연결하지 못했어요.")
    );
    eventually("the microphone closes", || !world.mic.is_open.load(SeqCst));
    world.voice().finish_listening();
    world.nothing_more();
}

#[test]
fn dropping_the_voice_closes_the_microphone() {
    let mut world = World::new(Manner::default());
    world.hold();
    world.voice.take();
    eventually("the microphone closes", || !world.mic.is_open.load(SeqCst));
}

#[test]
fn tells_the_transcript_so_far_and_then_the_whole() {
    let world = World::new(Manner {
        commits: vec!["Codex 작업 멈춰"],
        ..Manner::default()
    });
    world.hold();
    for _ in 0..6 {
        world.mic.hears(&PIECE);
    }
    assert_eq!(world.next(), Input::Hearing("Codex".into()));
    world.voice().finish_listening();
    let rest = world.until_heard();
    assert_eq!(rest.last(), Some(&Input::Heard("Codex 작업 멈춰".into())));
    world.nothing_more();

    let seen = world.seen.lock().unwrap();
    let query = query(&seen);
    assert_eq!(query["model_id"], ["scribe_v3_live"]);
    assert_eq!(query["audio_format"], ["pcm_16000"]);
    assert_eq!(query["commit_strategy"], ["manual"]);
    assert_eq!(query["language_code"], ["ko"]);
    assert_eq!(
        query["keyterms"],
        ["Claude Code", "Codex", "Antigravity", "rie"]
    );
    assert_eq!(query["secondary_languages"], ["en"]);
    assert_eq!(seen.keys, [fake::KEY]);
}

#[test]
fn a_long_speech_is_committed_on_the_way_and_put_together() {
    let world = World::new(Manner {
        commits: vec!["앞부분", "뒷부분"],
        ..Manner::default()
    });
    world.hold();
    for _ in 0..21 {
        world.mic.hears(&[0; 16_000]);
    }
    eventually("the first part is committed", || {
        world.seen.lock().unwrap().commits == 1
    });
    world.mic.hears(&[0; 16_000]);
    world.voice().finish_listening();
    assert_eq!(
        world.until_heard().last(),
        Some(&Input::Heard("앞부분 뒷부분".into()))
    );
    assert_eq!(world.seen.lock().unwrap().samples.len(), 22 * 16_000);
}

#[test]
fn what_was_said_before_the_line_opened_is_not_lost() {
    let world = World::new(Manner {
        slow: Duration::from_millis(200),
        commits: vec!["응"],
        ..Manner::default()
    });
    world.hold();
    world.mic.hears(&[3; 4_000]);
    world.voice().finish_listening();
    assert_eq!(world.until_heard().last(), Some(&Input::Heard("응".into())));
    let seen = world.seen.lock().unwrap();
    assert_eq!(seen.samples[..4_000], [3; 4_000]);
    assert!(
        seen.samples[4_000..].iter().all(|s| *s == 0),
        "a short word is padded with silence only"
    );
}

#[test]
fn a_press_without_words_always_says_why() {
    for (sound, why) in [
        ([0; 16_000], "마이크에서 소리가 들어오지 않았어요."),
        ([20; 16_000], "마이크에서 소리가 들어오지 않았어요."),
        ([900; 16_000], "말을 알아듣지 못했어요. 다시 말해 주세요."),
    ] {
        let world = World::new(Manner::default());
        world.hold();
        world.mic.hears(&sound);
        world.voice().finish_listening();
        assert_eq!(world.until_heard(), failed(why));
    }
}

#[test]
fn the_meter_follows_the_sound_and_stops_with_the_button() {
    let world = World::new(Manner::default());
    world.hold();
    world.mic.hears(&[0; 960]);
    world.mic.hears(&[2_000; 960]);
    world.mic.hears(&[0; 960]);
    let seen = world.loudness.lock().unwrap().clone();
    assert!(matches!(seen[..], [0, loud, 0] if loud > 150), "{seen:?}");
    world.voice().finish_listening();
    world.mic.hears(&[2_000; 960]);
    assert_eq!(world.loudness.lock().unwrap().len(), 3);
}

#[test]
fn every_failure_is_one_plain_sentence() {
    let refuse = |kind| Manner {
        refuse: Some(kind),
        ..Manner::default()
    };
    let status = |status| Manner {
        status: Some(status),
        ..Manner::default()
    };
    let cases = [
        (status(401), "ElevenLabs 키가 맞지 않아요."),
        (status(500), "말을 받아 적지 못했어요. 다시 말해 주세요."),
        (refuse("auth_error"), "ElevenLabs 키가 맞지 않아요."),
        (refuse("quota_exceeded"), "ElevenLabs 사용량을 다 썼어요."),
        (
            refuse("rate_limited"),
            "ElevenLabs가 붐벼요. 조금 뒤에 다시 말해 주세요.",
        ),
        (
            refuse("transcriber_error"),
            "말을 받아 적지 못했어요. 다시 말해 주세요.",
        ),
        (
            Manner {
                mute: true,
                ..Manner::default()
            },
            "말을 받아 적지 못했어요. 다시 말해 주세요.",
        ),
        (
            Manner {
                slow: Duration::from_secs(5),
                ..Manner::default()
            },
            "ElevenLabs에 연결하지 못했어요.",
        ),
    ];
    for (manner, sentence) in cases {
        let world = World::new(manner);
        world.voice().start_listening(None, &fake::listening());
        eventually("the microphone opened", || world.mic.hears_at_all());
        world.mic.hears(&PIECE);
        world.voice().finish_listening();
        assert_eq!(world.until_heard(), failed(sentence));
        world.nothing_more();
    }
}

#[test]
fn no_one_at_the_address_is_a_failure() {
    let world = World::with(Manner::default(), |config| {
        config.address = "http://127.0.0.1:1".into();
    });
    world.voice().start_listening(None, &fake::listening());
    assert_eq!(
        world.until_heard(),
        failed("ElevenLabs에 연결하지 못했어요.")
    );
}

#[test]
fn a_microphone_that_does_not_open_is_a_failure() {
    let world = World::new(Manner::default());
    world.mic.broken.store(true, SeqCst);
    world.voice().start_listening(None, &fake::listening());
    assert_eq!(world.until_heard(), failed("마이크를 켜지 못했어요."));
    world.voice().finish_listening();
    world.nothing_more();
}

#[test]
fn a_missing_key_is_asked_for_again_next_time() {
    let world = World::new(Manner {
        commits: vec!["안녕"],
        ..Manner::default()
    });
    world.key.0.lock().unwrap().take();
    world.voice().start_listening(None, &fake::listening());
    assert_eq!(
        world.until_heard(),
        failed("ElevenLabs 키를 찾지 못했어요.")
    );

    *world.key.0.lock().unwrap() = Some("another".into());
    eventually("the microphone closes", || !world.mic.is_open.load(SeqCst));
    world.hold();
    world.mic.hears(&PIECE);
    world.voice().finish_listening();
    assert_eq!(
        world.until_heard().last(),
        Some(&Input::Heard("안녕".into()))
    );
    assert_eq!(world.seen.lock().unwrap().keys, ["another"]);
}

#[test]
fn a_second_press_ends_the_first_and_each_is_answered() {
    let world = World::new(Manner::default());
    world.hold();
    world.voice().start_listening(None, &fake::listening());
    world.voice().finish_listening();
    assert_eq!(world.next(), too_short());
    assert_eq!(world.next(), too_short());
    world.nothing_more();
    eventually("the microphone closes", || !world.mic.is_open.load(SeqCst));
}

#[test]
fn the_picked_way_of_hearing_is_asked_of_the_device_and_the_service() {
    let world = World::new(Manner::default());
    world.hold_with(&fake::tuned(&[
        (Knob::MicRate, "24000"),
        (Knob::Denoise, "off"),
        (Knob::MicInput, "2"),
        (Knob::Names, "off"),
        (Knob::Language, "any"),
    ]));
    world.mic.hears(&[900; 24_000]);
    world.voice().finish_listening();
    world.until_heard();
    let ask = world.mic.asks.lock().unwrap()[0].clone();
    assert_eq!((ask.rate, ask.input), (24_000, Some(2)));
    let seen = world.seen.lock().unwrap();
    let query = query(&seen);
    assert_eq!(query["audio_format"], ["pcm_24000"]);
    for left_out in ["keyterms", "language_code", "secondary_languages"] {
        assert!(!query.contains_key(left_out), "{left_out}");
    }
}

#[test]
fn noise_is_taken_out_before_the_sound_is_sent() {
    let world = World::new(Manner::default());
    world.hold_with(&fake::tuned(&[(Knob::MicRate, "16000")]));
    assert_eq!(world.mic.asks.lock().unwrap()[0].rate, 48_000);
    // Deep, like a fan.
    let (mut random, mut level) = (1_u32, 0);
    let noise: Vec<i16> = std::iter::repeat_with(|| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        level = level * 49 / 50 + i32::from((random >> 16) as i16) / 64;
        level as i16
    })
    .take(3 * 48_000)
    .collect();
    for part in noise.chunks(441) {
        world.mic.hears(part);
    }
    world.voice().finish_listening();
    assert_eq!(
        world.until_heard(),
        failed("말을 알아듣지 못했어요. 다시 말해 주세요."),
        "there was sound, so the microphone works"
    );

    let seen = world.seen.lock().unwrap();
    assert_eq!(query(&seen)["audio_format"], ["pcm_16000"]);
    assert_eq!(seen.samples.len(), 3 * 16_000);
    let loud = |samples: &[i16]| {
        let sum: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
        (sum / samples.len() as f64).sqrt()
    };
    // It takes the denoiser a moment to learn what the noise is.
    let (before, after) = (loud(&noise), loud(&seen.samples[16_000..]));
    assert!(after < before / 10.0, "{before} {after}");
}
