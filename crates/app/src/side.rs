use rie_core::{Agent, Job, Mark, Phase, Room};
use rune::{
    Current, El, GrowthSpec, LineCap, ScrollSpec, Shape, Spring, TextStyle, Tx, col, el, row, text,
};

use crate::Ui;
use crate::pixels::{Face, avatar, mark};
use crate::theme::{Theme, seat, small};
use crate::window::BAND;

/// How a job comes into the list and leaves it.
pub const GROW: Spring = Spring::new(0.26, 0.0);

pub fn view(ui: &Ui, narrow: bool, t: &Theme) -> El {
    // One stack for every row: a row is always placed by the drawn heights above it, so a job
    // coming or going never slides under its neighbours.
    let people = Agent::ALL.into_iter().flat_map(|agent| {
        let jobs = ui.state.jobs_of(agent).map(|job| job_row(ui, job, t));
        std::iter::once(name(agent, t)).chain(jobs)
    });
    let list = col()
        .key("people")
        .role("navigation")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(8.0)
        .scroll(ScrollSpec::default())
        .growth(GrowthSpec {
            spring: GROW,
            ..GrowthSpec::default()
        })
        .child(rie(ui, t))
        .children(people);
    row()
        .key("side")
        .w(if narrow { 176.0 } else { 256.0 })
        .h_full()
        .fill(t.side)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .child(el().w_full().h(BAND).window_drag())
                .child(list)
                .child(el().w_full().padding(8.0).child(settings(ui, t))),
        )
        .child(el().w(1.0).h_full().fill(t.line))
}

fn link(ui: &Ui, key: String, room: Room, t: &Theme) -> El {
    let open = ui.state.room == room;
    let row = row()
        .key(key)
        .role("button")
        .focusable(true)
        .w_full()
        .h(48.0)
        .px(8.0)
        .radius(8.0)
        .items_center()
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.open(room, tx));
    if open {
        row.fill(t.sel).current(Current::Page)
    } else {
        row
    }
}

fn rie(ui: &Ui, t: &Theme) -> El {
    link(ui, "open-rie".into(), Room::Rie, t)
        .label("rie")
        .gap(10.0)
        .child(avatar(Face::Rie, 36.0, 0, t))
        .child(seat(text("rie").font(TextStyle::new(14.0, 600.0).lh(21.0))))
}

fn settings(ui: &Ui, t: &Theme) -> El {
    // Two sliders.
    let picture = Shape::new().stroke_svg(
        "M2 5h7M13 5h3M2 13h3M9 13h7M11 3a2 2 0 1 0 0 4a2 2 0 1 0 0-4M7 11a2 2 0 1 0 0 4a2 2 0 1 0 0-4",
        1.5,
        LineCap::Round,
        t.dim,
    );
    link(ui, "open-settings".into(), Room::Settings, t)
        .label("설정")
        .gap(8.0)
        .child(el().size(18.0, 18.0).shape(picture))
        .child(seat(
            text("설정").font(TextStyle::new(14.0, 500.0).lh(21.0)),
        ))
}

fn name(agent: Agent, t: &Theme) -> El {
    row()
        .key(agent.name())
        .role("heading")
        .level(3)
        .label(agent.name())
        .w_full()
        .h(42.0)
        .pt(14.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .child(avatar(Face::Agent(agent), 18.0, 0, t))
        .child(
            text(agent.name())
                .font(TextStyle::new(13.0, 600.0).lh(19.5))
                .color(t.dim),
        )
}

fn job_row(ui: &Ui, job: &Job, t: &Theme) -> El {
    let state = job.mark();
    let preview = job.preview();
    let words = col().grow(1.0).min_w(0.0).child(
        seat(text(&job.title))
            .font(TextStyle::new(14.0, 500.0).lh(18.9))
            .truncate(),
    );
    let words = if preview.is_empty() {
        words
    } else {
        words.child(text(preview.clone()).font(small()).truncate().color(
            if state == Mark::Waiting {
                t.wait
            } else {
                t.dim
            },
        ))
    };
    let condition = match (state, &job.phase) {
        (Mark::Waiting, _) => "허락 기다리는 중",
        (_, Phase::Working) => "일하는 중",
        (_, Phase::Checking) => job.between_steps(),
        (_, Phase::Done) => "끝남",
        (_, Phase::Stopped | Phase::Failed) => "멈춤",
    };
    link(ui, format!("open-{}", job.id.0), Room::Job(job.id), t)
        .label(format!("{}, {condition}", job.title))
        .description(preview)
        .arrives_whole()
        .gap(8.0)
        .child(
            row()
                .w(18.0)
                .justify_center()
                .child(mark(state, job.agent, t)),
        )
        .child(words)
}
