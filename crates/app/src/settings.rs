use rie_core::{Choice, Input, Knob, Pick, Voice, Voices};
use rune::{El, LineCap, ScrollSpec, Shape, TextStyle, Tx, col, el, row, text};

use crate::pixels::waiting;
use crate::theme::{Theme, body, seat, small};
use crate::{Ui, room};

pub fn view(ui: &Ui, taken: f32, t: &Theme) -> El {
    let page = col()
        .key("settings")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec::default())
        .child(
            col()
                .w_full()
                .max_w(560.0)
                // With the 8 inside each row, words start where the title above does.
                .px(12.0)
                .pt(20.0)
                .pb(20.0)
                .child(microphones(ui, t))
                .child(voices(ui, t).mt(28.0))
                .children(
                    Knob::GROUPS
                        .iter()
                        .map(|(name, knobs)| tuning(ui, name, knobs, t).mt(28.0)),
                ),
        );
    room::frame("settings", room::bar("설정", taken), t).child(page)
}

fn group(name: &'static str, rows: impl IntoIterator<Item = El>) -> El {
    titled(name, rows).role("radiogroup").label(name)
}

fn titled(name: &'static str, rows: impl IntoIterator<Item = El>) -> El {
    col()
        .key(name)
        .w_full()
        .child(
            row()
                .role("heading")
                .level(3)
                .label(name)
                .h(32.0)
                .px(8.0)
                .child(seat(text(name)).font(TextStyle::new(14.0, 600.0).lh(21.0))),
        )
        .children(rows)
}

fn microphones(ui: &Ui, t: &Theme) -> El {
    let known = &ui.state.microphones;
    let picked = ui.state.choices.microphone.as_ref();
    let usual = choice("mic-usual", "시스템 설정 따르기", picked.is_none(), t)
        .on_press(|ui: &mut Ui, tx: &mut Tx| ui.input(Input::UseMicrophone(None), tx));
    let usual = match &known.usual {
        Some(name) => usual.child(note(name, t)),
        None => usual,
    };
    let rows = known.all.iter().map(|microphone| {
        let on = picked.is_some_and(|p| p.id == microphone.id);
        microphone_row(microphone, on, t)
    });
    // A picked one that was pulled out still shows what is picked.
    let gone = picked
        .filter(|p| known.all.iter().all(|m| m.id != p.id))
        .map(|p| microphone_row(p, true, t).child(note("연결 안 됨", t).color(t.wait)));
    group("마이크", std::iter::once(usual).chain(rows).chain(gone))
}

fn microphone_row(microphone: &Pick, on: bool, t: &Theme) -> El {
    let pick = microphone.clone();
    choice(&format!("mic-{}", pick.id), &pick.name, on, t).on_press(
        move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::UseMicrophone(Some(pick.clone())), tx),
    )
}

fn voices(ui: &Ui, t: &Theme) -> El {
    let rows = match &ui.state.voices {
        Voices::Asking => vec![line().child(waiting(t))],
        Voices::Failed(why) => vec![
            line().child(text(why).font(body()).color(t.dim).shrink()),
            row().w_full().px(8.0).pt(4.0).child(again(t)),
        ],
        Voices::Listed(all) => {
            let picked = ui.state.choices.voice.as_ref();
            // With none picked rie speaks in the first one.
            let used = picked.or(all.first().map(|v| &v.pick));
            let gone = picked
                .filter(|p| all.iter().all(|v| v.pick.id != p.id))
                .map(|p| {
                    voice_choice(p, true, t).child(note("ElevenLabs에 없음", t).color(t.wait))
                });
            all.iter()
                .map(|voice| voice_row(ui, voice, used.is_some_and(|u| u.id == voice.pick.id), t))
                .chain(gone)
                .collect()
        }
    };
    group("목소리", rows)
}

fn voice_choice(voice: &Pick, on: bool, t: &Theme) -> El {
    let pick = voice.clone();
    choice(&format!("voice-{}", pick.id), &pick.name, on, t)
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::UseVoice(pick.clone()), tx))
}

fn voice_row(ui: &Ui, voice: &Voice, on: bool, t: &Theme) -> El {
    let choice = voice_choice(&voice.pick, on, t).grow(1.0).min_w(0.0);
    let choice = match &ui.state.sample_trouble {
        Some((id, why)) if *id == voice.pick.id => choice.child(note(why, t)),
        _ => choice,
    };
    let row = row().w_full().gap(4.0).items_center().child(choice);
    if voice.sample.is_none() {
        // Keeps the names of all rows equally long.
        return row.child(el().size(40.0, 40.0));
    }
    row.child(sample(ui, &voice.pick, t))
}

/// Plays the sample of a voice, and stops it while it plays.
fn sample(ui: &Ui, voice: &Pick, t: &Theme) -> El {
    let playing = ui.state.sampling.as_ref() == Some(&voice.id);
    let picture = if playing {
        el().size(11.0, 11.0).radius(2.0).fill(t.ink)
    } else {
        let triangle = Shape::new().fill_svg("M2 0.5L12 7L2 13.5Z", t.ink);
        el().size(14.0, 14.0).shape(triangle)
    };
    let id = voice.id.clone();
    el().key(format!("sample-{id}"))
        .role("button")
        .label(format!(
            "{} {}",
            voice.name,
            if playing {
                "멈추기"
            } else {
                "들어 보기"
            }
        ))
        .focusable(true)
        .size(40.0, 40.0)
        .radius(8.0)
        .center()
        .hover_fill(t.bubble)
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::Sample(id.clone()), tx))
        .child(picture)
}

fn again(t: &Theme) -> El {
    row()
        .key("ask-voices")
        .role("button")
        .label("다시 불러오기")
        .focusable(true)
        .h(34.0)
        .px(18.0)
        .radius(8.0)
        .items_center()
        .fill(t.sel)
        .on_press(|ui: &mut Ui, tx: &mut Tx| ui.input(Input::AskVoices, tx))
        .child(seat(text("다시 불러오기")).font(TextStyle::new(14.0, 600.0).lh(21.0)))
}

/// One row for each knob: its name, and all it can be set to side by side.
fn tuning(ui: &Ui, name: &'static str, knobs: &[Knob], t: &Theme) -> El {
    titled(
        name,
        knobs.iter().map(|&knob| {
            let now = ui.state.tuning.get(knob);
            row()
                .w_full()
                .px(8.0)
                .py(3.0)
                .gap(8.0)
                .items_start()
                .child(
                    row()
                        .w(132.0)
                        .h(34.0)
                        .items_center()
                        .child(seat(text(knob.name())).font(body())),
                )
                .child(
                    row()
                        .key(knob.id())
                        .role("radiogroup")
                        .label(knob.name())
                        .grow(1.0)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .flex_wrap()
                        .children(
                            knob.choices()
                                .iter()
                                .map(|choice| setting(knob, *choice, choice.0 == now, t)),
                        ),
                )
        }),
    )
}

fn setting(knob: Knob, (value, name): Choice, on: bool, t: &Theme) -> El {
    let words =
        seat(text(name)).font(TextStyle::new(14.0, if on { 600.0 } else { 400.0 }).lh(21.0));
    let button = row()
        .key(format!("{}-{value}", knob.id()))
        .role("radio")
        .checked(on)
        .label(name)
        .focusable(true)
        .h(34.0)
        .px(12.0)
        .radius(8.0)
        .items_center()
        .on_press(move |ui: &mut Ui, tx: &mut Tx| ui.input(Input::Tune(knob, value), tx));
    if on {
        button.fill(t.sel).child(words)
    } else {
        button.hover_fill(t.bubble).child(words.color(t.dim))
    }
}

fn line() -> El {
    row().w_full().h(40.0).px(8.0).gap(8.0).items_center()
}

fn note(words: &str, t: &Theme) -> El {
    text(words).font(small()).color(t.dim)
}

fn choice(key: &str, name: &str, on: bool, t: &Theme) -> El {
    let tick = el().size(18.0, 18.0);
    let tick = if on {
        tick.shape(Shape::new().stroke_svg("M3.5 9.5l3.5 3.5l7.5-8", 2.0, LineCap::Round, t.rie))
    } else {
        tick
    };
    line()
        .key(key)
        .role("radio")
        .checked(on)
        .label(name)
        .focusable(true)
        .radius(8.0)
        .hover_fill(t.bubble)
        .child(tick)
        .child(
            seat(text(name))
                .font(body())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
}
