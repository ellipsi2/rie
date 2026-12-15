mod fake;

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use fake::{Manner, World, eventually, line};
use rie_core::{Input, Knob, MessageId, Speaking};

fn spoken(message: u64, words: usize) -> Input {
    Input::Spoken(Speaking {
        message: MessageId(message),
        words,
    })
}

/// Lets the words be counted one by one on the way to `words`.
fn hears_words(world: &World, message: u64, words: usize) {
    let mut next = world.next();
    while next != spoken(message, words) {
        assert!(
            (1..words).any(|fewer| next == spoken(message, fewer)),
            "{next:?}"
        );
        next = world.next();
    }
}

fn silent(message: u64, why: &str) -> Input {
    Input::SpeechFailed {
        message: MessageId(message),
        why: why.into(),
    }
}

fn ended(message: u64) -> Input {
    Input::SpeechEnded(MessageId(message))
}

fn says(speech: Vec<Vec<Vec<u8>>>) -> Manner {
    Manner {
        speech,
        ..Manner::default()
    }
}

/// "안녕 나야": the second word begins at half a second.
fn hello() -> Vec<u8> {
    line(
        1.0,
        &[
            ("안", 0.0),
            ("녕", 0.2),
            (" ", 0.4),
            ("나", 0.5),
            ("야", 0.7),
        ],
    )
}

#[test]
fn words_are_told_as_they_are_heard_and_playing_starts_before_the_reply_is_complete() {
    let world = World::new(says(vec![vec![
        hello(),
        Vec::new(),
        line(1.0, &[(" ", 1.0), ("끝", 1.2)]),
    ]]));
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야 끝".into(),
        &rie_core::Tuning::default(),
    );
    let sound = world.sound(0);
    sound.play_until(0.1);
    assert_eq!(world.next(), spoken(1, 1));
    sound.play_until(0.45);
    world.nothing_more();
    sound.play_until(0.6);
    assert_eq!(world.next(), spoken(1, 2));

    world.go_on();
    sound.play_until(1.3);
    assert_eq!(world.next(), spoken(1, 3));
    world.nothing_more();
    sound.play_until(2.0);
    assert_eq!(world.next(), ended(1));
    assert_eq!(sound.pushed.lock().unwrap().len(), 96_000);

    let seen = world.seen.lock().unwrap();
    assert_eq!(seen.bodies[0]["text"], "안녕 나야 끝");
    assert_eq!(seen.bodies[0]["model_id"], "eleven_v4");
    assert_eq!(seen.voices, ["first"], "no voice is set");
}

#[test]
fn times_counted_from_the_start_of_each_chunk_work_too() {
    let world = World::new(says(vec![vec![
        hello(),
        line(1.0, &[(" ", 0.0), ("끝", 0.2)]),
    ]]));
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야 끝".into(),
        &rie_core::Tuning::default(),
    );
    let sound = world.sound(0);
    sound.play_until(1.1);
    hears_words(&world, 1, 2);
    sound.play_until(1.25);
    hears_words(&world, 1, 3);
}

#[test]
fn a_reply_cut_at_odd_places_plays_whole() {
    let mut whole = hello();
    let tail = whole.split_off(1_001);
    let world = World::new(says(vec![vec![whole, tail]]));
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    let sound = world.sound(0);
    sound.play_until(9.0);
    hears_words(&world, 1, 2);
    assert_eq!(world.next(), ended(1));
    assert_eq!(*sound.pushed.lock().unwrap(), [1; 48_000]);
}

#[test]
fn replies_are_read_in_order() {
    let world = World::new(says(vec![vec![hello()], vec![hello()]]));
    let voice = || Some("chosen/one".into());
    world.voice().speak(
        MessageId(1),
        voice(),
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    world.voice().speak(
        MessageId(2),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    world.sound(0).play_until(1.0);
    hears_words(&world, 1, 2);
    assert_eq!(world.next(), ended(1));
    world.sound(1).play_until(1.0);
    hears_words(&world, 2, 2);
    assert_eq!(world.next(), ended(2));
    assert_eq!(world.seen.lock().unwrap().voices, ["chosen/one", "first"]);
}

#[test]
fn a_hush_silences_at_once_and_empties_the_queue() {
    let world = World::new(says(vec![vec![hello()], vec![hello()]]));
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    world.voice().speak(
        MessageId(2),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    let sound = world.sound(0);
    sound.play_until(0.1);
    assert_eq!(world.next(), spoken(1, 1));
    world.voice().hush();
    assert!(sound.silenced.load(SeqCst));
    sound.play_until(1.0);
    world.nothing_more();

    world.voice().speak(
        MessageId(3),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    world.sound(1).play_until(1.0);
    hears_words(&world, 3, 2);
    assert_eq!(world.next(), ended(3));
}

#[test]
fn rie_does_not_talk_into_the_open_microphone() {
    let world = World::new(says(vec![vec![hello()]]));
    world.hold();
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    std::thread::sleep(Duration::from_millis(100));
    assert!(world.speaker.sounds.lock().unwrap().is_empty());
    world.voice().finish_listening();
    world.sound(0).play_until(1.0);
    assert_eq!(
        world.until_heard(),
        [Input::HearingFailed(
            "마이크 버튼을 누르고 있는 동안 말해 주세요.".into()
        )]
    );
    hears_words(&world, 1, 2);
    assert_eq!(world.next(), ended(1));
}

#[test]
fn speech_that_fails_says_why() {
    let cases = [
        (
            Manner {
                status: Some(401),
                ..Manner::default()
            },
            "ElevenLabs 키가 맞지 않아요.",
        ),
        (
            Manner {
                no_voices: true,
                ..Manner::default()
            },
            "ElevenLabs에 쓸 목소리가 없어요.",
        ),
        (
            says(vec![vec![b"not json\n".to_vec()]]),
            "소리 내어 읽지 못했어요.",
        ),
        (
            says(vec![vec![b"{}\n".to_vec(), Vec::new()]]),
            "소리 내어 읽지 못했어요.",
        ),
    ];
    for (manner, why) in cases {
        let world = World::new(manner);
        world.voice().speak(
            MessageId(1),
            None,
            "안녕".into(),
            &rie_core::Tuning::default(),
        );
        assert_eq!(world.next(), silent(1, why));
        world.nothing_more();
    }
}

#[test]
fn a_speaker_that_stands_still_does_not_hold_up_the_next_reply() {
    let world = World::new(says(vec![vec![hello()], vec![hello()]]));
    world.voice().speak(
        MessageId(1),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    world.voice().speak(
        MessageId(2),
        None,
        "안녕 나야".into(),
        &rie_core::Tuning::default(),
    );
    let stuck = world.sound(0);
    assert!(matches!(
        world.next(),
        Input::SpeechFailed {
            message: MessageId(1),
            ..
        }
    ));
    eventually("the stuck one is let go", || stuck.silenced.load(SeqCst));
    world.sound(1).play_until(1.0);
    hears_words(&world, 2, 2);
    assert_eq!(world.next(), ended(2));
}

#[test]
fn the_picked_model_and_sound_are_asked_for_and_played() {
    let world = World::new(says(vec![vec![hello()]]));
    let tuning = fake::tuned(&[
        (Knob::SpeechModel, "eleven_v4_turbo"),
        (Knob::SpeechRate, "24000"),
    ]);
    world
        .voice()
        .speak(MessageId(1), None, "안녕 나야".into(), &tuning);
    assert_eq!(world.sound(0).rate, 24_000);
    let seen = world.seen.lock().unwrap();
    assert_eq!(seen.bodies[0]["model_id"], "eleven_v4_turbo");
    assert_eq!(seen.formats, ["pcm_24000"]);
}

#[test]
fn the_mouth_follows_the_sound_that_is_heard_unless_it_is_turned_off() {
    for (lips, moves) in [("on", true), ("off", false)] {
        let loud = fake::loud_line(1.0, 4_000, &[("안", 0.0), ("녕", 0.2)]);
        let world = World::new(says(vec![vec![loud]]));
        let tuning = fake::tuned(&[(Knob::Lips, lips)]);
        world
            .voice()
            .speak(MessageId(1), None, "안녕".into(), &tuning);
        world.sound(0).play_until(0.5);
        assert_eq!(world.next(), spoken(1, 1));
        world.sound(0).play_until(2.0);
        assert_eq!(world.next(), ended(1));
        let mouth = world.mouth.lock().unwrap().clone();
        assert_eq!(mouth.iter().any(|loud| *loud > 150), moves, "{mouth:?}");
    }
}
