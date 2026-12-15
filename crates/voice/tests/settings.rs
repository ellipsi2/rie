//! What the settings show and play.

mod fake;

use std::sync::atomic::Ordering::SeqCst;

use fake::{Manner, World, eventually};
use rie_core::{Input, Microphones, Pick, Voice};

fn pick(id: &str, name: &str) -> Pick {
    Pick {
        id: id.into(),
        name: name.into(),
    }
}

fn sample(world: &World, voice: &str) {
    let address = world.address.clone();
    world
        .voice()
        .play_sample(voice.into(), format!("{address}/sample.mp3"));
}

#[test]
fn every_page_of_voices_is_listed_with_a_korean_sample_where_there_is_one() {
    let world = World::new(Manner::default());
    world.voice().list_voices();
    let voice = |id, name, sample: Option<&str>| Voice {
        pick: pick(id, name),
        sample: sample.map(String::from),
    };
    assert_eq!(
        world.next(),
        Input::Voices(vec![
            voice("first", "A", Some("https://x.example/a.mp3")),
            voice("second", "B", None),
            voice("third", "C", Some("https://x.example/ko.mp3")),
        ])
    );
}

#[test]
fn a_list_that_does_not_come_says_why() {
    let refused = |status| Manner {
        status: Some(status),
        ..Manner::default()
    };
    let none = Manner {
        no_voices: true,
        ..Manner::default()
    };
    for (manner, why) in [
        (refused(401), "ElevenLabs 키가 맞지 않아요."),
        (refused(500), "목소리를 불러오지 못했어요."),
        (none, "ElevenLabs에 쓸 목소리가 없어요."),
    ] {
        let world = World::new(manner);
        world.voice().list_voices();
        assert_eq!(world.next(), Input::VoicesFailed(why.into()));
    }
}

#[test]
fn a_sample_plays_to_its_end_and_its_host_never_sees_the_key() {
    let world = World::new(Manner::default());
    sample(&world, "a");
    let sound = world.sound(0);
    assert_eq!(sound.rate, 44_100);
    eventually("all of it is pushed", || sound.finished.load(SeqCst));
    let pushed = sound.pushed.lock().unwrap().clone();
    assert!((43_000..48_000).contains(&pushed.len()), "{}", pushed.len());
    assert!(
        pushed.iter().any(|s| s.abs() > 1_000),
        "a tone, not silence"
    );
    world.nothing_more();
    sound.play_until(9.0);
    assert_eq!(world.next(), Input::SampleEnded("a".into()));
    let seen = world.seen.lock().unwrap();
    assert!(!seen.sample_headers[0].contains_key("xi-api-key"));
    assert!(seen.keys.is_empty());
}

#[test]
fn a_hushed_sample_stops_at_once_and_reports_nothing() {
    let world = World::new(Manner::default());
    sample(&world, "a");
    let sound = world.sound(0);
    world.voice().hush();
    assert!(sound.silenced.load(SeqCst));
    world.nothing_more();
}

#[test]
fn a_sample_that_cannot_be_played_says_so() {
    let world = World::new(Manner {
        bad_sample: true,
        ..Manner::default()
    });
    sample(&world, "a");
    let why = "들려주지 못했어요.".into();
    let voice = "a".into();
    assert_eq!(world.next(), Input::SampleFailed { voice, why });
}

#[test]
fn microphones_are_told_when_they_change_and_none_is_opened() {
    let world = World::new(Manner::default());
    let built_in = Microphones {
        usual: Some("MacBook".into()),
        all: vec![pick("m1", "MacBook")],
    };
    *world.mic.connected.lock().unwrap() = built_in.clone();
    world.voice().watch_microphones(true);
    assert_eq!(world.next(), Input::Microphones(built_in.clone()));
    world.nothing_more();

    let mut both = built_in;
    both.all.push(pick("m2", "AirPods"));
    *world.mic.connected.lock().unwrap() = both.clone();
    assert_eq!(world.next(), Input::Microphones(both));

    world.voice().watch_microphones(false);
    *world.mic.connected.lock().unwrap() = Microphones::default();
    std::thread::sleep(std::time::Duration::from_millis(1_200));
    world.nothing_more();
    assert_eq!(world.mic.opened.load(SeqCst), 0);
}

#[test]
fn the_picked_microphone_is_the_one_opened() {
    let world = World::new(Manner::default());
    world
        .voice()
        .start_listening(Some("m2".into()), &fake::listening());
    eventually("it opens", || world.mic.is_open.load(SeqCst));
    world.voice().finish_listening();
    world.until_heard();
    world.hold();
    assert_eq!(*world.mic.ids.lock().unwrap(), [Some("m2".into()), None]);
}
