use rie_core::Mic;
use rune::{Curve, Easing, El, LineCap, Shape, Transition, Tx, el, row, text, text_input};

use crate::Ui;
use crate::pixels::wave;
use crate::theme::{Theme, body, seat};

pub const DRAFT: &str = "draft";
pub const HEARD: &str = "heard";

pub fn view(ui: &Ui, t: &Theme) -> El {
    let listening = ui.listening();
    let field = row()
        .key("field")
        .grow(1.0)
        .min_w(0.0)
        .h(40.0)
        .px(17.0)
        .radius(20.0)
        .items_center()
        .border(1.0, if listening { t.mic } else { t.line })
        .child(
            row()
                .key("wave")
                .h(20.0)
                .w(if listening { 60.0 } else { 0.0 })
                .mr(if listening { 10.0 } else { 0.0 })
                .clip_x()
                .frame_motion(Curve::tween(0.2, Easing::ENTER))
                .child(wave(&ui.state.loudness, t)),
        )
        .child(words(ui, t));
    let field = if listening {
        field
    } else {
        field.focus_within_ring(1.0, -1.0, t.me)
    };
    row()
        .w_full()
        .pt(12.0)
        .px(20.0)
        .pb(16.0)
        .gap(8.0)
        .items_center()
        .child(field)
        .child(button(ui, t))
}

fn words(ui: &Ui, t: &Theme) -> El {
    match &ui.state.mic {
        Mic::Off => seat(text_input(&ui.draft, body()))
            .key(DRAFT)
            .launch_fill(t.me)
            .transition(Transition::none())
            .label("메시지")
            .placeholder("메시지", t.dim)
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .no_focus_ring()
            .px(1.0)
            .on_edit(|ui: &mut Ui| &mut ui.draft)
            .on_submit(|ui: &mut Ui, tx: &mut Tx| ui.send(tx)),
        // Text longer than the field keeps its newest words in view.
        Mic::Held { heard, .. } | Mic::Finishing { heard, .. } => row()
            .key("hearing")
            .transition(Transition::none())
            .grow(1.0)
            .min_w(0.0)
            .px(1.0)
            .justify_end()
            .clip_x()
            .child(seat(
                text(heard)
                    .key(HEARD)
                    .launch_fill(t.me)
                    .font(body())
                    .min_w_frac(1.0),
            )),
    }
}

fn button(ui: &Ui, t: &Theme) -> El {
    let (name, picture) = if ui.writing() {
        ("보내기", "M10 16V4M5 9l5-5 5 5")
    } else {
        (
            "누르고 말하기",
            "M10 2a3 3 0 0 1 3 3v4a3 3 0 0 1-6 0V5a3 3 0 0 1 3-3zM4 9.5a6 6 0 0 0 12 0M10 15.5V18",
        )
    };
    let picture = Shape::new().stroke_svg(picture, 1.8, LineCap::Round, t.on_me);
    el().key("go")
        .role("button")
        .label(name)
        .focusable(true)
        .press_on_space_release()
        .size(40.0, 40.0)
        .radius(20.0)
        .center()
        .fill(if ui.listening() { t.mic } else { t.me })
        .on_pressing_change(|ui: &mut Ui, down, tx: &mut Tx| ui.hold(down, tx))
        .on_press(|ui: &mut Ui, tx: &mut Tx| ui.click(tx))
        .child(el().size(20.0, 20.0).mt(-0.5).mb(0.5).shape(picture))
}
