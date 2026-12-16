use std::ops::Range;

use rie_core::{Approval, Body, FileChange, Input, Job, JobId, Mark, Message, Room, Speaker};
use rune::{El, Span, TextStyle, Tx, col, el, row, text};

use crate::Ui;
use crate::pixels::{Face, avatar, mark, waiting};
use crate::room::bubble_key;
use crate::theme::{Theme, body, code, seat, small, time};

pub fn view(ui: &Ui, all: &[Message], at: usize, still: bool, t: &Theme) -> El {
    let message = &all[at];
    let mine = message.from == Speaker::User;
    let before = at.checked_sub(1).map(|i| &all[i]);
    let starts = before.is_none_or(|m| m.from != message.from);
    let clock = match all.get(at + 1) {
        Some(next) if next.from == message.from && next.time == message.time => "",
        _ => &message.time,
    };
    let above = match before {
        None => 0.0,
        Some(_) if starts || mine => 16.0,
        Some(_) => 4.0,
    };

    let time = seat(text(clock).font(time()).color(t.dim));
    let line = row().items_end().gap(6.0).min_w(0.0).shrink();
    let bubble = match (&message.body, ui.state.room) {
        (Body::Did(work), Room::Job(id)) => {
            let what = ui.state.job(id).map_or(&*work.what, |job| job.about(work));
            step(work.deed.over(), what, t).key(bubble_key(message.id))
        }
        _ => bubble(ui, message, still, t),
    };
    if mine {
        return row()
            .w_full()
            .pt(above)
            .justify_end()
            .child(line.child(time).child(bubble));
    }

    let face = match message.from {
        Speaker::Agent(agent) => Face::Agent(agent),
        Speaker::Rie | Speaker::User => Face::Rie,
    };
    let loudness = match ui.state.speaking {
        Some(speaking) if speaking.message == message.id => ui.state.voice_loudness,
        _ => 0,
    };
    let name = match message.from {
        _ if ui.state.room == Room::Rie => None,
        Speaker::Agent(agent) => Some(agent.name()),
        Speaker::Rie | Speaker::User => Some("rie"),
    };
    let head = starts.then(|| (avatar(face, 36.0, loudness, t), name));
    from_left(above, head, line.child(bubble).child(time), t)
}

/// A line of someone else than the user, under the face and name of who starts to speak.
fn from_left(above: f32, head: Option<(El, Option<&'static str>)>, line: El, t: &Theme) -> El {
    let words = col().min_w(0.0).shrink();
    let (face, words) = match head {
        Some((face, Some(name))) => {
            let name = text(name).font(small()).color(t.dim).mb(3.0);
            (face, words.child(name))
        }
        Some((face, None)) => (face, words),
        None => (el().size(36.0, 1.0), words),
    };
    row()
        .w_full()
        .pt(above)
        .gap(10.0)
        .items_start()
        .child(face)
        .child(words.child(line))
}

/// What is done and to what, on one line.
fn step(words: &'static str, what: &str, t: &Theme) -> El {
    let line = row()
        .min_w(0.0)
        .shrink()
        .gap(6.0)
        .items_center()
        .child(text(words).font(small()).color(t.dim));
    if what.is_empty() {
        line
    } else {
        line.child(
            text(what)
                .font(code())
                .color(t.dim)
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
    }
}

/// The line at the end of a working job for step `at` of those going on.
pub fn doing(ui: &Ui, job: &Job, at: usize, t: &Theme) -> El {
    let steps = ui.doing(job);
    let Some((work, seconds)) = steps.get(at) else {
        return el();
    };
    let (words, what) = match work {
        Some(work) => (work.deed.going_on(), job.about(work)),
        None => (job.between_steps(), ""),
    };
    let mut line = step(words, what, t)
        .key(format!("doing-{at}"))
        .role("status")
        .label(format!("{words} {what}").trim_end().to_owned());
    if *seconds > 0 {
        line = line.child(text(elapsed(*seconds)).font(small()).color(t.ink));
    }
    let line = line.child(mark(Mark::Working, job.agent, t));
    let starts = at == 0
        && job
            .log
            .last()
            .is_none_or(|m| m.from != Speaker::Agent(job.agent));
    let head = starts.then(|| {
        let face = avatar(Face::Agent(job.agent), 36.0, 0, t);
        (face, Some(job.agent.name()))
    });
    from_left(if starts { 16.0 } else { 4.0 }, head, line, t)
}

fn elapsed(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}초"),
        (0, m, s) => format!("{m}분 {s}초"),
        (h, m, _) => format!("{h}시간 {m}분"),
    }
}

pub fn thinking(t: &Theme) -> El {
    row()
        .w_full()
        .pt(16.0)
        .gap(10.0)
        .items_start()
        .child(avatar(Face::Rie, 36.0, 0, t))
        .child(
            row()
                .key("thinking-dots")
                .role("status")
                .label("생각하는 중")
                .h(37.0)
                .px(13.0)
                .items_center()
                .radius(14.0)
                .fill(t.bubble)
                .child(waiting(t)),
        )
}

fn bubble(ui: &Ui, message: &Message, still: bool, t: &Theme) -> El {
    let mine = message.from == Speaker::User;
    let shape = col()
        .key(bubble_key(message.id))
        .shrink()
        .max_w(520.0)
        .px(13.0)
        .py(8.0)
        .radius(14.0)
        .items_start()
        .fill(if mine { t.me } else { t.bubble });
    match &message.body {
        Body::Text(words) => shape.child(prose(ui, message, words, still, t)),
        Body::Change(change) => shape.child(diff(change, t)),
        Body::Did(work) => shape.child(step(work.deed.over(), &work.what, t)),
        Body::Ask { job, approval } => {
            let in_job = ui.state.room != Room::Rie;
            let line = if in_job {
                approval.reason.as_deref().unwrap_or_default().into()
            } else {
                ui.body_text(&message.body)
            };
            let shape = if line.is_empty() {
                shape
            } else {
                shape.child(prose(ui, message, &line, still, t))
            };
            let shape = shape.child(pre(&approval.detail, line.is_empty(), t));
            if ui.state.is_pending(*job, &approval.id) {
                shape.child(answers(*job, approval, t))
            } else {
                shape
            }
        }
    }
}

fn prose(ui: &Ui, message: &Message, words: &str, still: bool, t: &Theme) -> El {
    let ink = if message.from == Speaker::User {
        t.on_me
    } else {
        t.ink
    };
    let speaking = ui.state.speaking.is_some_and(|s| s.message == message.id);
    let spans = speaking.then(|| {
        word_ranges(words)
            .enumerate()
            .map(|(i, word)| {
                let light = ui.brightness(message.id, i, still);
                Span::new(word.start, word.end).color(ink.alpha(light))
            })
            .collect::<Vec<_>>()
    });
    seat(text(words))
        .font(body())
        .color(ink)
        .wrap_anywhere()
        .no_wrap_ranges(word_ranges(words).filter(|word| stays_whole(&words[word.clone()])))
        .shrink()
        .selectable(true)
        .selection_color(ink.alpha(0.2))
        .spans(spans.unwrap_or_default())
}

/// Hangul breaks between words, not inside them, unless the word could not fit a line.
fn stays_whole(word: &str) -> bool {
    const LONGEST: usize = 14;
    word.chars().count() <= LONGEST && word.chars().any(|c| ('가'..='힣').contains(&c))
}

fn word_ranges(text: &str) -> impl Iterator<Item = Range<usize>> {
    text.split_whitespace().map(move |word| {
        let start = word.as_ptr() as usize - text.as_ptr() as usize;
        start..start + word.len()
    })
}

fn sheet(alone: bool, t: &Theme) -> El {
    col()
        .self_stretch()
        .mt(if alone { 4.0 } else { 8.0 })
        .mb(4.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(t.code)
}

fn lines(all: String, spans: Vec<Span>, t: &Theme) -> El {
    text(all)
        .font(code())
        .wrap_anywhere()
        .shrink()
        .selectable(true)
        .selection_color(t.ink.alpha(0.2))
        .spans(spans)
}

fn pre(detail: &str, alone: bool, t: &Theme) -> El {
    sheet(alone, t).child(lines(detail.to_owned(), Vec::new(), t))
}

fn diff(change: &FileChange, t: &Theme) -> El {
    let mut all = change.path.clone();
    let mut spans = Vec::new();
    for line in &change.lines {
        all.push('\n');
        let from = all.len();
        all.push_str(line);
        let color = match line.bytes().next() {
            Some(b'+') => t.add,
            Some(b'-') => t.del,
            _ => continue,
        };
        spans.push(Span::new(from, all.len()).color(color));
    }
    sheet(true, t).child(lines(all, spans, t))
}

fn answers(job: JobId, approval: &Approval, t: &Theme) -> El {
    let button = |name: &'static str, allow: bool| {
        let approval = approval.id.clone();
        row()
            .key(name)
            .role("button")
            .label(name)
            .focusable(true)
            .h(34.0)
            .px(18.0)
            .radius(8.0)
            .items_center()
            .on_press(move |ui: &mut Ui, tx: &mut Tx| {
                ui.input(
                    Input::Pressed {
                        job,
                        approval: approval.clone(),
                        allow,
                    },
                    tx,
                );
            })
            .child(
                seat(text(name))
                    .font(TextStyle::new(14.0, 600.0).lh(21.0))
                    .color(if allow { t.on_me } else { t.ink }),
            )
    };
    // The sheet above leaves 4 of the 8 points between them.
    row()
        .mt(4.0)
        .mb(4.0)
        .gap(8.0)
        .child(button("거절", false).fill(t.sel))
        .child(button("허락", true).fill(t.me))
}
