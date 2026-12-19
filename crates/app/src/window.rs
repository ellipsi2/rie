use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rie_core::{
    Body, Effect, Input, Job, JobId, Mark, MessageId, Mic, Report, Room, Speaker, Speaking, State,
    Work,
};
use rune::{
    App, AppSpec, Chord, ChordKey, ChordMod, Curve, Cx, Easing, El, FontSmoothing, KeyEvent,
    MenuItem, TextEdit, Titlebar, Transition, Tx, WakeKey, row,
};

use crate::theme::theme;
use crate::{FakeHands, Hands, SCENES, Store, Unplugged, composer, room, scenes, side};

pub const BAND: f32 = 52.0;

/// How long one spoken word takes to light up.
const LIGHT_UP: f64 = 0.16;

/// Where the state is kept, in place of the usual folder.
const DATA: &str = "RIE_BOT_DATA";
/// Set to act out a story instead of using the outside world.
const FAKE: &str = "RIE_BOT_FAKE";

pub struct Ui {
    pub state: State,
    pub draft: TextEdit,
    hands: Box<dyn Hands>,
    store: Option<Store>,
    clock: fn() -> String,
    lit: Lit,
    pace: Pace,
    /// A press on the microphone button went down, so the click it ends in is not another one.
    holding: bool,
}

/// When each word of the reply being read aloud lit up.
#[derive(Default)]
struct Lit {
    message: Option<MessageId>,
    began: f64,
    since: Vec<f64>,
    now: f64,
}

impl Lit {
    fn follow(&mut self, speaking: Option<Speaking>, now: f64) {
        self.now = now;
        let Some(speaking) = speaking else {
            *self = Lit::default();
            return;
        };
        if self.message != Some(speaking.message) {
            self.message = Some(speaking.message);
            self.began = now;
            self.since.clear();
        }
        self.since.resize(speaking.words, now);
    }

    fn moving(&self) -> bool {
        let latest = self.since.last().unwrap_or(&self.began);
        self.message.is_some() && self.now - latest < LIGHT_UP
    }
}

/// How long each step of the working jobs has been going on. Times are in milliseconds of the
/// wall clock, which goes on while the window is hidden.
#[derive(Default)]
struct Pace {
    /// By job and step. A job between two steps has one without a name.
    since: HashMap<(JobId, Option<String>), i64>,
    now: i64,
    /// Holds still in a still picture.
    stopped: bool,
}

impl Pace {
    /// The one wake that moves the seconds on.
    const WAKE: WakeKey = WakeKey::new(1);

    fn follow(&mut self, state: &State, now: i64) {
        self.now = now;
        let mut since = HashMap::new();
        for job in state.jobs.iter().filter(|j| j.mark() == Mark::Working) {
            let mut steps: Vec<_> = job.doing.iter().map(|step| Some(step.id.clone())).collect();
            if steps.is_empty() {
                steps.push(None);
            }
            for step in steps {
                let key = (job.id, step);
                let began = self.since.get(&key).copied().unwrap_or(now);
                since.insert(key, began);
            }
        }
        self.since = since;
    }

    /// Asks to be woken when the next second shown in `room` is full.
    fn wait(&self, room: Room, tx: &mut Tx) {
        let next = self
            .since
            .iter()
            .filter(|((job, _), _)| room == Room::Job(*job) && !self.stopped)
            .map(|(_, began)| 1000 - (self.now - began).rem_euclid(1000))
            .min();
        match next {
            Some(ms) => tx.wake_after_key(Self::WAKE, Duration::from_millis(ms.unsigned_abs())),
            None => tx.cancel_wake(Self::WAKE),
        }
    }
}

impl Ui {
    pub fn new(state: State, hands: Box<dyn Hands>, store: Option<Store>) -> Self {
        Self {
            state,
            draft: TextEdit::new(""),
            hands,
            store,
            clock: || chrono::Local::now().format("%H:%M").to_string(),
            lit: Lit::default(),
            pace: Pace::default(),
            holding: false,
        }
    }

    /// Uses `clock` for the `HH:MM` written next to messages.
    pub fn with_clock(mut self, clock: fn() -> String) -> Self {
        self.clock = clock;
        self
    }

    /// Shows `state` at rest, with nothing on its way.
    pub(crate) fn show(&mut self, state: State) {
        self.lit.follow(state.speaking, -LIGHT_UP);
        self.lit.now = 0.0;
        self.pace.stopped = true;
        self.pace.follow(&state, 0);
        self.pace.now = 154_000;
        self.state = state;
    }

    /// Takes in what happened and carries out what follows from it.
    pub fn input(&mut self, input: Input, tx: &mut Tx) {
        let from = match &input {
            Input::Heard(_) => Some(composer::HEARD),
            Input::Typed(_) => Some(composer::DRAFT),
            _ => None,
        };
        let said = self.state.talk.len();
        let shown = (self.state.room, room::rows(self));
        let jobs = self.state.jobs.len();

        for effect in self.state.update(input, &(self.clock)()) {
            match (effect, &self.store) {
                (Effect::Save, Some(store)) => store.save(&self.state),
                (Effect::Save, None) => {}
                (effect, _) => self.hands.act(effect, &self.state),
            }
        }

        if self.state.jobs.len() != jobs || (self.state.room, room::rows(self)) != shown {
            tx.animated();
        }
        if self.state.jobs.len() != jobs {
            tx.motion(side::GROW);
        }
        if let Some(message) = self.state.talk[said..]
            .iter()
            .find(|m| m.from == Speaker::User)
            && self.state.room == Room::Rie
        {
            tx.scroll_to_bottom(room::LOG);
            if let Some(from) = from {
                tx.motion_curve(Curve::tween(0.32, Easing::ENTER));
                tx.launch(from, room::bubble_key(message.id));
            }
        }
        self.lit.follow(self.state.speaking, tx.clock());
        if self.lit.moving() {
            tx.wake_after(Duration::ZERO);
        }
        self.pace.stopped = false;
        self.pace.follow(&self.state, tx.unix_ms());
        self.pace.wait(self.state.room, tx);
    }

    /// What `job` is in the middle of and for how many seconds, or only that it thinks.
    pub fn doing<'a>(&self, job: &'a Job) -> Vec<(Option<&'a Work>, u64)> {
        let seconds = |step: Option<&String>| {
            let began = self.pace.since.get(&(job.id, step.cloned()));
            let ms = began.map_or(0, |began| self.pace.now - began);
            u64::try_from(ms / 1000).unwrap_or(0)
        };
        if job.mark() != Mark::Working {
            Vec::new()
        } else if job.doing.is_empty() {
            vec![(None, seconds(None))]
        } else {
            let steps = job.doing.iter();
            steps
                .map(|step| (Some(&step.work), seconds(Some(&step.id))))
                .collect()
        }
    }

    pub fn open(&mut self, room: Room, tx: &mut Tx) {
        self.input(Input::Open(room), tx);
    }

    /// Sends what is written. On macOS the Return that finishes a Hangul syllable arrives
    /// right after the finished syllable, so one press sends the whole text.
    pub fn send(&mut self, tx: &mut Tx) {
        let text = self.draft.text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.draft.clear();
        self.input(Input::Typed(text), tx);
    }

    pub fn writing(&self) -> bool {
        self.draft.is_composing() || !self.draft.text.trim().is_empty()
    }

    pub fn listening(&self) -> bool {
        matches!(self.state.mic, Mic::Held { .. })
    }

    /// The button went down or came up, by pointer or Space.
    pub fn hold(&mut self, down: bool, tx: &mut Tx) {
        if !down {
            self.input(Input::MicUp, tx);
        } else if !self.writing() {
            self.holding = true;
            self.input(Input::MicDown, tx);
        }
    }

    /// The button was clicked. A screen reader clicks without holding, so for it one click
    /// starts listening and the next one ends it.
    pub fn click(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.holding) {
            return;
        }
        if self.writing() {
            self.send(tx);
        } else if self.listening() {
            self.input(Input::MicUp, tx);
        } else {
            self.input(Input::MicDown, tx);
        }
    }

    /// How brightly word `index` of `message` shows.
    pub fn brightness(&self, message: MessageId, index: usize, still: bool) -> f32 {
        const DARK: f32 = 0.28;
        let part = |from: f64| {
            let part = ((self.lit.now - from) / LIGHT_UP).clamp(0.0, 1.0) as f32;
            if still { 1.0 } else { Easing::EASE.eval(part) }
        };
        if self.state.speaking.is_none_or(|s| s.message != message) {
            return 1.0;
        }
        // The whole message showed until its reading began.
        let dimmed = 1.0 - (1.0 - DARK) * part(self.lit.began);
        match self.lit.since.get(index) {
            Some(since) => dimmed.max(DARK + (1.0 - DARK) * part(*since)),
            None => dimmed,
        }
    }

    pub fn body_text<'a>(&self, body: &'a Body) -> std::borrow::Cow<'a, str> {
        match body {
            Body::Text(text) => text.into(),
            Body::Change(change) => change.path.as_str().into(),
            Body::Did(work) => work.what.as_str().into(),
            Body::Ask { job, approval } => match self.state.job(*job) {
                Some(job) => rie_core::ask_line(job.agent, &job.title, approval).into(),
                None => approval.reason.as_deref().unwrap_or_default().into(),
            },
        }
    }

    fn leave(&mut self) {
        if let Some(store) = &self.store {
            store.flush();
        }
        // The process ends without dropping the window's state, and the agents end with the hands.
        self.hands = Box::new(Unplugged);
    }
}

fn poll(ui: &mut Ui, now: f64, tx: &mut Tx) -> bool {
    if !ui.listening() {
        ui.holding = false;
    }
    let ticked = !ui.pace.stopped && matches!(ui.state.room, Room::Job(_)) && {
        let before = std::mem::replace(&mut ui.pace.now, tx.unix_ms());
        ui.pace.wait(ui.state.room, tx);
        before != ui.pace.now
    };
    if !ui.lit.moving() {
        return ticked;
    }
    ui.lit.now = now;
    if ui.lit.moving() {
        tx.wake_after(Duration::ZERO);
    }
    true
}

fn view(ui: &Ui, cx: &mut Cx<Ui>) -> El {
    let t = theme(cx.system_dark());
    cx.foreground(t.ink);
    cx.focus_ring(2.0, 2.0, t.me);
    row()
        .w_full()
        .h_full()
        .fill(t.win)
        // Naming the fade loads the layers it draws with, which rune's unnamed default does not.
        .transition(Transition::opacity())
        .child(side::view(ui, cx.window_width() <= 700.0, t))
        .child(room::view(
            ui,
            cx.is_reduced_motion(),
            cx.chrome_insets().trailing,
            t,
        ))
}

/// Opens the settings with the keys of their menu item. On Windows a window with a title bar
/// of its own has no menu, and the keys of the menu go unheard.
fn on_key(ui: &mut Ui, key: &KeyEvent, tx: &mut Tx) -> bool {
    const SETTINGS: Chord = Chord::new(ChordKey::Char(',')).with(ChordMod::Primary);
    let wanted = SETTINGS.matches(key);
    if wanted {
        ui.open(Room::Settings, tx);
    }
    wanted
}

/// The window without its state, for [`run`] and for tests that drive it without a screen.
pub fn app(init: impl FnOnce() -> Ui + 'static) -> App<Ui> {
    let spec = AppSpec {
        min_size: Some((560.0, 400.0)),
        families: ("System Font, Apple SD Gothic Neo", "ui-monospace"),
        scenes: SCENES,
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::without_init("rie-bot", (1040.0, 680.0), view)
    };
    spec.with_init(init)
        // The mockup's `-webkit-font-smoothing: antialiased`.
        .font_smoothing(FontSmoothing::Off)
        .titlebar(Titlebar::new(BAND).traffic_lights(18.0, 20.0))
        .standard_menus()
        .menu_item(
            MenuItem::new("설정…", |ui: &mut Ui, tx: &mut Tx| {
                ui.open(Room::Settings, tx)
            })
            .id("settings")
            .key_equivalent("mod+,".parse().expect("a known key")),
        )
        .tab_visits_controls(true)
        .on_focus(|ui, focused, tx| {
            if !focused {
                ui.input(Input::MicUp, tx);
            }
        })
        .on_close(|ui, _| ui.leave())
        .on_quit(|ui, _| ui.leave())
}

/// Opens the window and runs it until it closes. `hands` is asked for the parts that touch
/// the outside world, unless `RIE_BOT_FAKE` is set.
pub fn run(hands: fn(Report) -> Box<dyn Hands>) {
    let sender = Arc::new(std::sync::OnceLock::<rune::AppHandle<Ui>>::new());
    let report: Report = {
        let sender = sender.clone();
        Arc::new(move |input| {
            if let Some(window) = sender.get() {
                window.update(move |ui, tx| ui.input(input, tx));
            }
        })
    };
    let app = app(move || open(hands, report));
    let _ = sender.set(app.handle());
    app.run();
}

fn open(hands: fn(Report) -> Box<dyn Hands>, report: Report) -> Ui {
    let fake = std::env::var_os(FAKE).is_some();
    let headless = rune::tooling::is_headless();
    let path = std::env::var_os(DATA)
        .map(PathBuf::from)
        .or_else(|| (!fake && !headless).then(|| rie_agents::data_dir().join("state.json")));
    let (store, state) = match path.map(Store::open) {
        Some((store, state)) => (Some(store), state),
        None => (None, None),
    };
    let state = match state {
        Some(state) => state,
        None if fake => scenes::past(),
        None => State::default(),
    };
    let hands = if fake {
        Box::new(FakeHands::new(report.clone(), &state, 1.0))
    } else if headless {
        Box::new(Unplugged)
    } else {
        hands(report.clone())
    };
    if !headless {
        // Waits in line until the window is there.
        report(Input::Woke);
    }
    let ui = Ui::new(state, hands, store);
    if headless {
        ui.with_clock(scenes::noon)
    } else {
        ui
    }
}
