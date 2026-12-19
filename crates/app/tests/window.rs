//! Drives the window the way a person does, without a screen, and checks what it asks for.

use std::cell::RefCell;
use std::rc::Rc;

use rie_app::{Hands, SCENES, Ui, app};
use rie_core::{
    AgentEvent, Approval, ApprovalId, Body, Decision, Deed, Effect, Input, Job, JobId, Knob, Mic,
    Phase, Pick, Reply, Room, Speaker, Stand, State, Voices, Work,
};
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

type Done = Rc<RefCell<Vec<Effect>>>;

struct Recorder(Done);

impl Hands for Recorder {
    fn act(&mut self, effect: Effect, _: &State) {
        self.0.borrow_mut().push(effect);
    }
}

struct Window {
    rt: Runtime<Ui>,
    done: Done,
}

impl Window {
    fn empty() -> Self {
        Self::with(|_| {})
    }

    fn scene(name: &str) -> Self {
        let scene = SCENES.iter().find(|(n, _)| *n == name).unwrap().1;
        Self::with(scene)
    }

    fn with(scene: fn(&mut Ui)) -> Self {
        let done = Done::default();
        let hands = Recorder(done.clone());
        let mut rt = app(move || {
            let mut ui =
                Ui::new(State::default(), Box::new(hands), None).with_clock(|| "14:13".into());
            scene(&mut ui);
            ui
        })
        .headless_runtime((1040.0, 680.0), Env::default());
        rt.set_wall_time(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1));
        rt.frame(0.0);
        rt.window_focus(true);
        let mut window = Self { rt, done };
        window.settle();
        window
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn down(&mut self, key: &str) -> (f32, f32) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.frame(1.0 / 60.0);
        (x, y)
    }

    fn click_once(&mut self, key: &str) {
        let (x, y) = self.down(key);
        self.rt.pointer_up(x, y);
    }

    fn click(&mut self, key: &str) {
        self.click_once(key);
        self.settle();
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.rt.frame(1.0 / 60.0);
    }

    fn write(&mut self, text: &str) {
        self.key(Key::Text(text.into()));
    }

    fn happens(&mut self, input: Input) {
        self.rt.update(|ui, tx| ui.input(input, tx));
        self.settle();
    }

    fn state(&self) -> &State {
        &self.rt.state.state
    }

    fn done(&self) -> Vec<Effect> {
        self.done.take()
    }

    fn label(&self, key: &str) -> String {
        let tree = self.rt.elements();
        let found = tree.iter().find(|e| e.key.as_deref() == Some(key));
        found.and_then(|e| e.label.clone()).unwrap_or_default()
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.rt
            .presented(key)
            .unwrap_or_else(|| panic!("no {key}"))
            .0
    }

    fn last_bubble(&self) -> [f32; 4] {
        let id = self.state().talk.last().unwrap().id.0;
        self.rect(&format!("said-{id}"))
    }

    fn job(&self, title: &str) -> JobId {
        self.state()
            .jobs
            .iter()
            .find(|j| j.title == title)
            .unwrap()
            .id
    }
}

const LOGIN: &str = "로그인 화면 고치기";

#[test]
fn holding_the_button_records_until_it_is_let_go() {
    let mut w = Window::empty();
    let (x, y) = w.down("go");
    assert!(matches!(w.state().mic, Mic::Held { .. }));
    assert_eq!(w.done(), [Effect::Hush, Effect::StartListening]);
    assert!(w.rt.find("draft").is_none());

    w.happens(Input::Hearing("지금 어디까지".into()));
    assert_eq!(w.rect("wave")[2], 60.0);

    w.rt.pointer_up(x, y);
    w.settle();
    assert!(matches!(w.state().mic, Mic::Finishing { .. }));
    assert_eq!(w.done(), [Effect::FinishListening]);
    assert_eq!(w.rect("wave")[2], 0.0);

    w.happens(Input::Heard("지금 어디까지 했어?".into()));
    assert_eq!(w.state().talk[0].from, Speaker::User);
    assert!(w.state().thinking());
    assert!(w.rt.find("thinking-dots").is_some());
}

#[test]
fn letting_go_outside_the_button_stops_recording_too() {
    let mut w = Window::empty();
    w.down("go");
    w.rt.pointer_move(400.0, 200.0);
    w.rt.frame(1.0 / 60.0);
    assert!(matches!(w.state().mic, Mic::Held { .. }));
    w.rt.pointer_up(400.0, 200.0);
    w.settle();
    assert!(matches!(w.state().mic, Mic::Finishing { .. }));
}

#[test]
fn recording_stops_when_the_window_loses_focus() {
    let mut w = Window::empty();
    w.down("go");
    w.done();
    w.rt.window_focus(false);
    w.settle();
    assert_eq!(w.done(), [Effect::FinishListening]);
}

#[test]
fn space_held_on_the_button_records_once_until_it_comes_up() {
    let mut w = Window::empty();
    for _ in 0..20 {
        if w.rt.presented_focus_key() == Some("go") {
            break;
        }
        w.key(Key::Tab);
    }
    assert_eq!(w.rt.presented_focus_key(), Some("go"));
    for _ in 0..5 {
        w.write(" ");
    }
    assert!(matches!(w.state().mic, Mic::Held { .. }));
    w.rt.key_up(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    w.settle();
    assert_eq!(
        w.done(),
        [
            Effect::Hush,
            Effect::StartListening,
            Effect::FinishListening
        ]
    );
}

#[test]
fn a_screen_reader_starts_and_ends_recording_with_one_click_each() {
    let mut w = Window::empty();
    let click = |w: &mut Window| {
        w.rt.accessibility_action("go", rune::accesskit::Action::Click, None);
        w.settle();
    };
    click(&mut w);
    assert!(matches!(w.state().mic, Mic::Held { .. }));
    click(&mut w);
    assert!(matches!(w.state().mic, Mic::Finishing { .. }));
}

#[test]
fn tab_reaches_every_control_in_reading_order() {
    let mut w = Window::scene("4-approval");
    let mut order = Vec::new();
    for _ in 0..12 {
        w.key(Key::Tab);
        order.push(w.rt.presented_focus_key().unwrap_or_default().to_owned());
    }
    let order: Vec<_> = order.iter().map(String::as_str).collect();
    let open = |title| format!("open-{}", w.job(title).0);
    let expected = [
        "open-rie".to_owned(),
        open(LOGIN),
        open("첫 화면 글꼴 바꾸기"),
        open("결제 오류 찾기"),
        open("주문 목록 화면 만들기"),
        "open-settings".into(),
        "거절".into(),
        "허락".into(),
        "draft".into(),
        "go".into(),
    ];
    assert_eq!(order[..10], expected);
}

#[test]
fn return_sends_what_was_written() {
    let mut w = Window::empty();
    w.click("draft");
    assert_eq!(w.label("go"), "누르고 말하기");
    w.write("안녕");
    assert_eq!(w.label("go"), "보내기");
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.state().talk[0].body, Body::Text("안녕".into()));
    assert!(matches!(&w.done()[..], [Effect::AskBrain(turn)] if turn.said == "안녕"));
    assert_eq!(w.rt.state.draft.text, "");
    assert_eq!(w.label("go"), "누르고 말하기");
}

#[test]
fn blank_text_is_not_sent() {
    let mut w = Window::empty();
    w.click("draft");
    w.write("  ");
    w.key(Key::Enter);
    assert!(w.state().talk.is_empty());
    assert!(w.done().is_empty());
}

#[test]
fn the_arrow_sends_and_does_not_record() {
    let mut w = Window::empty();
    w.click("draft");
    w.write("안녕");
    w.click("go");
    assert_eq!(w.state().talk.len(), 1);
    assert_eq!(w.state().mic, Mic::Off);
    assert!(matches!(&w.done()[..], [Effect::AskBrain(_)]));
}

#[test]
fn a_syllable_still_being_composed_is_not_sent() {
    let mut w = Window::empty();
    w.click("draft");
    w.rt.ime(Ime::Preedit("가".into(), Some((3, 3)), Vec::new()));
    w.rt.frame(1.0 / 60.0);
    assert_eq!(w.label("go"), "보내기");
    w.key(Key::Enter);
    assert!(w.state().talk.is_empty());
    w.rt.ime(Ime::Commit("강".into()));
    w.rt.frame(1.0 / 60.0);
    assert!(w.state().talk.is_empty());
    w.key(Key::Enter);
    assert_eq!(w.state().talk[0].body, Body::Text("강".into()));
}

#[test]
fn a_sent_message_travels_from_the_field_to_its_place() {
    let mut w = Window::scene("1-talk");
    w.click("draft");
    w.write("지금 어디까지 했어?");
    let field = w.rect("field");
    w.key(Key::Enter);
    let start = w.last_bubble();
    assert!(start[1] > field[1] - 60.0, "starts by the field: {start:?}");
    assert!(start[0] < 420.0, "starts where the text was: {start:?}");
    w.settle();
    let end = w.last_bubble();
    assert!(
        (end[0] + end[2] - 1020.0).abs() < 0.5,
        "ends at the right: {end:?}"
    );
    assert!(end[1] < start[1], "and goes up");
}

#[test]
fn a_request_is_answered_once_with_its_button() {
    for (button, allow) in [("허락", true), ("거절", false)] {
        let mut w = Window::scene("4-approval");
        let login = w.job(LOGIN);
        w.click(button);
        assert!(w.done().contains(&Effect::AnswerJob {
            job: login,
            approval: ApprovalId("push".into()),
            allow,
        }));
        assert!(w.rt.find("허락").is_none());
        assert!(w.rt.find("거절").is_none());
    }
}

#[test]
fn a_request_can_be_answered_in_its_own_room() {
    let mut w = Window::scene("5-job");
    w.click("허락");
    assert!(
        w.done()
            .iter()
            .any(|e| matches!(e, Effect::AnswerJob { allow: true, .. }))
    );
}

#[test]
fn a_withdrawn_request_loses_its_buttons() {
    let mut w = Window::scene("4-approval");
    let login = w.job(LOGIN);
    w.happens(Input::Agent(
        login,
        AgentEvent::AskGone(ApprovalId("push".into())),
    ));
    assert!(w.rt.find("허락").is_none());
}

#[test]
fn a_job_is_stopped_and_then_cleared_from_its_room() {
    let mut w = Window::scene("1-talk");
    let login = w.job(LOGIN);
    w.click(&format!("open-{}", login.0));
    assert_eq!(w.state().room, Room::Job(login));
    assert!(w.rt.find("field").is_none(), "job rooms are view only");
    assert_eq!(w.label("stop"), "로그인 화면 고치기 멈추기");

    w.click("stop");
    assert_eq!(w.done(), [Effect::StopJob(login)]);
    assert_eq!(w.state().job(login).unwrap().phase, Phase::Stopped);
    assert_eq!(w.label("clear"), "로그인 화면 고치기 치우기");

    w.click("clear");
    assert!(matches!(&w.done()[..], [Effect::ForgetJob(job)] if job.id == login));
    assert_eq!(w.state().room, Room::Rie);
    assert!(w.rt.find(&format!("open-{}", login.0)).is_none());
}

#[test]
fn rows_never_cover_each_other_while_a_cleared_job_leaves() {
    let mut w = Window::scene("5-job");
    w.click("stop");
    let Room::Job(open) = w.state().room else {
        panic!("a job is open")
    };
    let last = w
        .state()
        .jobs_of(rie_core::Agent::Antigravity)
        .next()
        .unwrap()
        .id;
    let last = format!("open-{}", last.0);
    let start = w.rect(&last)[1];
    w.click_once("clear");
    let mut tops = Vec::new();
    for _ in 0..60 {
        w.rt.frame(1.0 / 60.0);
        let mut rows: Vec<[f32; 4]> = ["Claude Code", "Codex", "Antigravity"]
            .iter()
            .map(|k| k.to_string())
            .chain(w.state().jobs.iter().map(|j| format!("open-{}", j.id.0)))
            .map(|key| w.rect(&key))
            .collect();
        rows.sort_by(|a, b| a[1].total_cmp(&b[1]));
        for pair in rows.windows(2) {
            assert!(pair[0][1] + pair[0][3] <= pair[1][1] + 0.1, "{pair:?}");
        }
        tops.push(w.rect(&last)[1]);
    }
    assert!(
        tops.iter().any(|y| *y < start - 4.0 && *y > start - 44.0),
        "{tops:?}"
    );
    assert!((tops[59] - (start - 48.0)).abs() < 0.5, "{tops:?}");
    assert!(w.state().job(open).is_none());
}

#[test]
fn a_new_job_grows_into_the_list() {
    let mut w = Window::scene("1-talk");
    w.happens(Input::Typed("코덱스로 하나 더.".into()));
    let reply = Reply {
        say: "Codex에 맡겼어요.".into(),
        actions: vec![rie_core::Action::Start {
            agent: rie_core::Agent::ClaudeCode,
            project: "/p".into(),
            title: "새 일".into(),
            prompt: "해 줘.".into(),
            after: None,
        }],
        ..Reply::default()
    };
    let codex = |w: &Window| w.rect(&format!("open-{}", w.job("결제 오류 찾기").0))[1];
    let before = codex(&w);
    w.rt.update(|ui, tx| ui.input(Input::Replied(reply), tx));
    let mut seen = Vec::new();
    for _ in 0..40 {
        w.rt.frame(1.0 / 60.0);
        seen.push(codex(&w) - before);
    }
    assert!(seen[0] < 24.0, "starts small: {seen:?}");
    assert!(
        seen.windows(2).all(|s| s[1] >= s[0] - 0.01),
        "never jumps back: {seen:?}"
    );
    assert!((seen[39] - 48.0).abs() < 0.5, "ends at one row: {seen:?}");
}

#[test]
fn a_conversation_opens_at_its_end_and_stays_there() {
    let mut w = Window::scene("long-talk");
    let bottom = 612.0 - 20.0;
    let end = |w: &Window| {
        let [_, y, _, h] = w.last_bubble();
        y + h
    };
    assert!((end(&w) - bottom).abs() < 0.5);
    w.happens(Input::Typed("하나 더.".into()));
    w.happens(Input::Replied(Reply {
        say: "네.".into(),
        ..Reply::default()
    }));
    assert!((end(&w) - bottom).abs() < 0.5, "{}", end(&w));
}

#[test]
fn reading_older_messages_is_not_interrupted() {
    let mut w = Window::scene("long-talk");
    w.rt.wheel(700.0, 300.0, 900.0);
    w.settle();
    assert_eq!(w.rt.scroll_at_bottom("log-rie"), Some(false));
    let before = w.rt.scroll_offset_f64("log-rie").unwrap().0;
    let login = w.job(LOGIN);
    let ask = Approval {
        id: ApprovalId("a".into()),
        reason: None,
        detail: "rm -rf build".into(),
    };
    w.happens(Input::Agent(login, AgentEvent::Asked(ask)));
    assert_eq!(w.rt.scroll_at_bottom("log-rie"), Some(false));
    let after = w.rt.scroll_offset_f64("log-rie").unwrap().0;
    assert!((after - before).abs() < 1.0, "{before} to {after}");

    // Saying something goes back to the end.
    w.click("draft");
    w.write("안녕");
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.rt.scroll_at_bottom("log-rie"), Some(true));
}

#[test]
fn a_long_request_shows_all_of_it() {
    let w = Window::scene("long-request");
    let tree = w.rt.accessibility_json().to_string();
    assert!(tree.contains("part-01.tar.gz"));
    assert!(tree.contains("part-60.tar.gz"));
    assert!(tree.contains("./scripts/release.sh"));
}

#[test]
fn reduced_motion_puts_things_in_place_at_once() {
    let mut w = Window::empty();
    w.rt.set_system_reduced_motion(true);
    w.down("go");
    w.rt.frame(1.0 / 60.0);
    w.rt.frame(1.0 / 60.0);
    assert_eq!(w.rect("wave")[2], 60.0);
}

#[test]
fn nothing_moves_when_nothing_happens() {
    let working = Window::scene("1-talk");
    assert!(working.rt.next_wake().is_some());
    let mut w = Window::empty();
    w.settle();
    assert!(!w.rt.animating());
    assert_eq!(w.rt.next_wake(), None);
}

#[test]
fn every_scene_draws_in_both_sizes() {
    for (name, _) in SCENES {
        let mut w = Window::scene(name);
        w.rt.set_viewport((560.0, 400.0), 1.0);
        w.settle();
        assert!(w.rect("side")[2] == 176.0, "{name}");
    }
}

#[test]
fn the_settings_open_in_place_of_the_conversation() {
    let mut w = Window::scene("1-talk");
    w.click("open-settings");
    assert_eq!(w.state().room, Room::Settings);
    assert_eq!(
        w.done(),
        [Effect::WatchMicrophones(true), Effect::ListVoices]
    );
    assert!(w.rt.find("field").is_none());
    w.click("open-rie");
    assert_eq!(w.done(), [Effect::WatchMicrophones(false)]);
    assert!(w.rt.find("field").is_some());
}

#[test]
fn a_microphone_and_a_voice_are_picked_with_a_click() {
    let mut w = Window::scene("settings");
    let pick = |id: &str, name: &str| {
        Some(Pick {
            id: id.into(),
            name: name.into(),
        })
    };
    w.click("mic-m3");
    assert_eq!(
        w.state().choices.microphone,
        pick("m3", "Studio Display 마이크")
    );
    w.click("mic-usual");
    assert_eq!(w.state().choices.microphone, None);
    w.click("voice-v1");
    assert_eq!(w.state().choices.voice, pick("v1", "Sarah"));
}

#[test]
fn a_sample_is_played_and_stopped_with_the_same_button() {
    let mut w = Window::scene("settings");
    assert_eq!(w.label("sample-v4"), "Chris 멈추기");
    assert!(w.rt.find("sample-v5").is_none(), "it has no recording");
    w.click("sample-v4");
    assert_eq!(w.done(), [Effect::Hush]);
    assert_eq!(w.label("sample-v4"), "Chris 들어 보기");
    w.click("sample-v1");
    let done = w.done();
    assert!(
        matches!(&done[..], [Effect::Hush, Effect::PlaySample { voice, .. }] if voice == "v1"),
        "{done:?}"
    );
    assert_eq!(w.state().choices.voice.as_ref().unwrap().id, "v3");
    w.click("open-rie");
    assert!(w.done().contains(&Effect::Hush), "leaving silences it");
}

#[test]
fn voices_that_did_not_come_can_be_asked_for_again() {
    let mut w = Window::scene("settings-trouble");
    w.click("ask-voices");
    assert_eq!(w.done(), [Effect::ListVoices]);
    assert_eq!(w.state().voices, Voices::Asking);
}

#[test]
fn opening_the_settings_under_a_held_button_ends_the_recording() {
    let mut w = Window::empty();
    w.down("go");
    w.done();
    // As the menu's ⌘, does.
    w.rt.update(|ui, tx| ui.open(Room::Settings, tx));
    w.settle();
    assert_eq!(w.done()[0], Effect::FinishListening);
    assert!(matches!(w.state().mic, Mic::Finishing { .. }));
}

#[test]
fn the_settings_open_with_their_keys_even_while_writing() {
    let mut w = Window::empty();
    w.click("draft");
    w.write("쓰는 중");
    w.rt.key(KeyEvent {
        key: Key::Text(",".into()),
        mods: Mods {
            cmd: true,
            ctrl: cfg!(not(target_os = "macos")),
            logo: cfg!(target_os = "macos"),
            ..Mods::default()
        },
    });
    w.settle();
    assert_eq!(w.state().room, Room::Settings);
}

#[test]
fn every_setting_shows_what_holds_and_changes_with_a_click() {
    let mut w = Window::scene("settings");
    w.rt.set_viewport((1040.0, 4000.0), 1.0);
    w.settle();
    for knob in Knob::GROUPS.iter().flat_map(|(_, knobs)| *knobs) {
        for (value, _) in knob.choices() {
            w.click(&format!("{}-{value}", knob.id()));
            assert_eq!(w.state().tuning.get(*knob), *value);
        }
    }
}

#[test]
fn a_working_job_shows_what_it_does_and_for_how_long() {
    let mut w = Window::scene("1-talk");
    let job = w.state().jobs[0].id;
    let shown = |w: &Window, text: &str| {
        let tree = w.rt.elements();
        tree.iter().any(|e| e.text.as_deref() == Some(text))
    };
    w.happens(Input::Open(Room::Job(job)));
    assert!(shown(&w, "생각하는 중"));

    let work = Work {
        deed: Deed::Run,
        what: "bun test".into(),
    };
    w.happens(Input::Agent(job, AgentEvent::Began("1".into(), work)));
    assert!(shown(&w, "명령 실행 중") && shown(&w, "bun test") && shown(&w, "1초"));
    assert!(!shown(&w, "생각하는 중"));
    for _ in 0..65 {
        w.rt.frame(1.0);
    }
    assert!(shown(&w, "1분 6초"), "nothing happened but time");

    w.happens(Input::Agent(job, AgentEvent::Over("1".into(), true)));
    assert!(shown(&w, "명령 실행") && shown(&w, "bun test"));
    assert!(!shown(&w, "명령 실행 중") && shown(&w, "생각하는 중"));

    w.happens(Input::Agent(job, AgentEvent::Finished));
    assert!(!shown(&w, "생각하는 중") && shown(&w, "bun test"));
    assert!(shown(&w, Job::CHECKING));
    let run = w.done().into_iter().find_map(|effect| match effect {
        Effect::Weigh { run, .. } => Some(run),
        _ => None,
    });
    w.happens(Input::Weighed {
        run: run.unwrap(),
        decision: Ok(Decision {
            stands: Stand::Done,
            reply: Reply {
                say: "고쳤어요.".into(),
                ..Reply::default()
            },
        }),
    });
    assert!(!shown(&w, Job::CHECKING));
    assert_eq!(w.state().jobs[0].phase, Phase::Done);
}
