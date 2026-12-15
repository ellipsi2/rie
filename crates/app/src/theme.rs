use std::sync::LazyLock;

use rie_core::Agent;
use rune::{Color, El, TextStyle};

pub struct Theme {
    pub win: Color,
    pub side: Color,
    pub sel: Color,
    pub line: Color,
    pub ink: Color,
    pub dim: Color,
    pub bubble: Color,
    pub me: Color,
    pub on_me: Color,
    pub code: Color,
    pub agents: [Color; 3],
    pub rie: Color,
    pub wait: Color,
    pub rest: Color,
    pub mic: Color,
    pub add: Color,
    pub del: Color,
}

impl Theme {
    pub fn agent(&self, agent: Agent) -> Color {
        match agent {
            Agent::ClaudeCode => self.agents[0],
            Agent::Codex => self.agents[1],
            Agent::Antigravity => self.agents[2],
        }
    }
}

static LIGHT: LazyLock<Theme> = LazyLock::new(|| Theme {
    win: Color::srgb(0xffffff),
    side: Color::srgb(0xf5f5f7),
    sel: Color::srgb(0xe3e4e8),
    line: Color::srgb(0xdcdde1),
    ink: Color::srgb(0x1b1c1f),
    dim: Color::srgb(0x6a6d75),
    bubble: Color::srgb(0xeeeff2),
    me: Color::srgb(0x1f6feb),
    on_me: Color::srgb(0xffffff),
    code: Color::srgb(0xffffff),
    agents: [0xd9541e, 0x0b8a5c, 0x7a4fe0].map(Color::srgb),
    rie: Color::srgb(0x1f6feb),
    wait: Color::srgb(0xa86400),
    rest: Color::srgb(0xa9acb4),
    mic: Color::srgb(0xd92f26),
    add: Color::srgb(0x0b7a50),
    del: Color::srgb(0xc22f26),
});

static DARK: LazyLock<Theme> = LazyLock::new(|| Theme {
    win: Color::srgb(0x1c1d20),
    side: Color::srgb(0x242529),
    sel: Color::srgb(0x35373d),
    line: Color::srgb(0x35373d),
    ink: Color::srgb(0xececef),
    dim: Color::srgb(0x9fa2ab),
    bubble: Color::srgb(0x2c2e33),
    me: Color::srgb(0x2a6fdd),
    on_me: Color::srgb(0xffffff),
    code: Color::srgb(0x1c1d20),
    agents: [0xf5814f, 0x35c48e, 0xa98bff].map(Color::srgb),
    rie: Color::srgb(0x6ba3ff),
    wait: Color::srgb(0xf0b03c),
    rest: Color::srgb(0x666a73),
    mic: Color::srgb(0xff5a4f),
    add: Color::srgb(0x4cca97),
    del: Color::srgb(0xff7b72),
});

pub fn theme(dark: bool) -> &'static Theme {
    if dark { &DARK } else { &LIGHT }
}

/// Sets a 14 or 11 point line half a point lower. The design was measured in WebKit, which
/// rounds how far a font rises above its baseline to whole points; rune does not.
pub fn seat(line: El) -> El {
    line.mt(0.5).mb(-0.5)
}

pub fn body() -> TextStyle {
    TextStyle::new(14.0, 400.0).lh(21.0)
}

pub fn small() -> TextStyle {
    TextStyle::new(12.0, 400.0).lh(18.0)
}

pub fn time() -> TextStyle {
    TextStyle::new(11.0, 400.0).lh(16.5)
}

pub fn code() -> TextStyle {
    TextStyle::new(12.0, 400.0).lh(19.2).mono()
}
