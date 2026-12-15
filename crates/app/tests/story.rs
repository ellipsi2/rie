//! The make-believe outside world, from an order to its end, through the window.

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rie_app::{FakeHands, SCENES, Ui, app};
use rie_core::{Agent, Input, Mark, Mic, Phase, Report, State};
use rune::{Env, Runtime};

struct Story {
    rt: Runtime<Ui>,
    news: Receiver<Input>,
}

impl Story {
    fn begin() -> Self {
        let (send, news) = channel();
        let send = Mutex::new(send);
        let report: Report = Arc::new(move |input| {
            let _ = send.lock().unwrap().send(input);
        });
        let mut rt = app(move || {
            let mut past = Ui::new(State::default(), Box::new(rie_app::Unplugged), None);
            SCENES[0].1(&mut past);
            let hands = FakeHands::new(report, &past.state, 0.02);
            Ui::new(past.state, Box::new(hands), None)
        })
        .headless_runtime((1040.0, 680.0), Env::default());
        rt.frame(0.0);
        Self { rt, news }
    }

    fn until(&mut self, what: &str, reached: impl Fn(&State) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !reached(&self.rt.state.state) {
            assert!(Instant::now() < end, "never: {what}");
            if let Ok(input) = self.news.recv_timeout(Duration::from_millis(50)) {
                self.rt.update(|ui, tx| ui.input(input, tx));
            }
            self.rt.frame(1.0 / 60.0);
        }
        for _ in 0..40 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn press(&mut self, key: &str) -> (f32, f32) {
        let at = self.rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.rt.pointer_down(at.0, at.1);
        self.rt.frame(1.0 / 60.0);
        at
    }

    fn order_by_voice(&mut self) {
        let (x, y) = self.press("go");
        self.until(
            "words are heard",
            |s| matches!(&s.mic, Mic::Held { heard, .. } if heard.ends_with("맡겨 줘.")),
        );
        self.rt.pointer_up(x, y);
        self.until("a job for Antigravity", |s| {
            s.jobs_of(Agent::Antigravity).next().is_some()
        });
        self.until("a request", |s| {
            s.jobs.iter().any(|j| j.mark() == Mark::Waiting)
        });
    }
}

#[test]
fn an_order_is_given_and_its_request_is_allowed() {
    let mut story = Story::begin();
    story.order_by_voice();
    let (x, y) = story.press("허락");
    story.rt.pointer_up(x, y);
    story.until("the login job ends", |s| {
        s.jobs
            .iter()
            .any(|j| j.title == "로그인 화면 고치기" && j.phase == Phase::Done)
    });
    story.until("the reading ends", |s| s.speaking.is_none());
    assert!(story.rt.find("허락").is_none());
}

#[test]
fn a_request_can_be_refused_out_loud() {
    let mut story = Story::begin();
    story.order_by_voice();
    story
        .rt
        .update(|ui, tx| ui.input(Input::Typed("아니, 하지 마.".into()), tx));
    story.until("the login job ends", |s| {
        s.jobs.iter().any(|j| {
            j.title == "로그인 화면 고치기"
                && j.phase == Phase::Done
                && j.preview().contains("올리지 않았어요")
        })
    });
}
