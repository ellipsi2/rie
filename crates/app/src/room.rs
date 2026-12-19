use rie_core::{Input, Job, Message, MessageId, Room};
use rune::{El, GrowthSpec, ScrollSpec, Shape, TextStyle, Transition, Tx, col, el, row, text};

use crate::theme::{Theme, seat};
use crate::window::BAND;
use crate::{Ui, composer, message, settings};

pub const LOG: &str = "log-rie";

pub fn bubble_key(id: MessageId) -> String {
    format!("said-{}", id.0)
}

/// What the open room shows, oldest first.
pub fn messages(ui: &Ui) -> &[Message] {
    match ui.state.room {
        Room::Rie => &ui.state.talk,
        Room::Job(id) => ui.state.job(id).map_or(&[], |job| &job.log),
        Room::Settings => &[],
    }
}

fn job(ui: &Ui) -> Option<&Job> {
    match ui.state.room {
        Room::Job(id) => ui.state.job(id),
        Room::Rie | Room::Settings => None,
    }
}

/// How many lines the open room has: its messages and what goes on now.
pub fn rows(ui: &Ui) -> usize {
    let now = match ui.state.room {
        Room::Rie => usize::from(ui.state.thinking()),
        _ => job(ui).map_or(0, |job| ui.doing(job).len()),
    };
    messages(ui).len() + now
}

/// `taken` is how much of the right end of the top bar the window's own buttons take.
pub fn view(ui: &Ui, still: bool, taken: f32, t: &'static Theme) -> El {
    let key = match ui.state.room {
        Room::Rie => LOG.to_owned(),
        Room::Job(id) => format!("log-{}", id.0),
        Room::Settings => return settings::view(ui, taken, t),
    };
    let lines = col()
        .key("rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            rows(ui),
            57.0,
            // Messages are only ever added at the end. Going by place keeps the row of the
            // waiting dots for the reply that takes over from them.
            |_: &Ui, i| i.to_string().into(),
            move |ui: &Ui, i| {
                match messages(ui).get(i) {
                    Some(_) => message::view(ui, messages(ui), i, still, t),
                    None => match job(ui) {
                        Some(job) => message::doing(ui, job, i - job.log.len(), t),
                        None => message::thinking(t),
                    },
                }
                .arrives_whole()
            },
        );
    let log = col()
        .key(key.clone())
        .role("log")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec::stick_bottom())
        .child(
            col()
                .w_full()
                .min_h_frac(1.0)
                .justify_end()
                .padding(20.0)
                .child(lines),
        );

    let room = frame(&key, header(job(ui), taken, t), t).child(log);
    if job(ui).is_none() {
        room.child(composer::view(ui, t))
    } else {
        room
    }
}

/// The right side of the window with its top bar.
pub fn frame(key: &str, bar: El, t: &Theme) -> El {
    col()
        .key(format!("room-{key}"))
        .transition(Transition::none())
        .instant_entrances()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(bar)
        .child(el().w_full().h(1.0).fill(t.line))
}

pub fn bar(title: &str, taken: f32) -> El {
    row()
        .w_full()
        .h(BAND - 1.0)
        .pl(20.0)
        .pr(20.0 + taken)
        .gap(8.0)
        .items_center()
        .window_drag()
        .child(
            seat(text(title))
                .font(TextStyle::new(14.0, 700.0).lh(21.0))
                .truncate(),
        )
}

fn header(job: Option<&Job>, taken: f32, t: &Theme) -> El {
    let bar = bar(job.map_or("rie", |job| &job.title), taken);
    let Some(job) = job else { return bar };
    bar.child(
        text(job.project_name())
            .font(TextStyle::new(13.0, 400.0).lh(19.5))
            .color(t.dim),
    )
    .child(el().grow(1.0))
    .child(end_button(job, t))
}

/// Stops a job that goes on and clears away one that is not.
fn end_button(job: &Job, t: &Theme) -> El {
    let id = job.id;
    let button = el()
        .role("button")
        .focusable(true)
        .size(32.0, 32.0)
        .radius(8.0)
        .center()
        .hover_fill(t.bubble);
    if job.goes_on() {
        button
            .key("stop")
            .label(format!("{} 멈추기", job.title))
            .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::Stop(id), tx))
            .child(
                el().size(11.0, 11.0)
                    .mt(-0.5)
                    .mb(0.5)
                    .radius(2.0)
                    .fill(t.ink),
            )
    } else {
        let cross =
            Shape::new().stroke_svg("M1 1L10 10M10 1L1 10", 1.8, rune::LineCap::Round, t.ink);
        button
            .key("clear")
            .label(format!("{} 치우기", job.title))
            .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::Clear(id), tx))
            .child(el().size(11.0, 11.0).mt(-0.5).mb(0.5).shape(cross))
    }
}
