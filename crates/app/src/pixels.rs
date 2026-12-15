//! The pixel pictures: avatars, state marks, the voice wave and the waiting dots. All but
//! the wave are one element that rune steps on its own clock; the wave is the real loudness.

use std::collections::VecDeque;
use std::sync::LazyLock;

use rie_core::{Agent, Mark, State};
use rune::{Color, Cycle, DotCycle, DotCycleDot, El, col, el, row};

use crate::theme::Theme;

const TICK: f32 = 0.09;
const FPS: f32 = 1.0 / TICK;

type Dots = &'static [DotCycleDot];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Rie,
    Agent(Agent),
}

const CLAUDE: [&str; 9] = [
    "....#....",
    ".#..#..#.",
    "..#.#.#..",
    "...###...",
    "#########",
    "...###...",
    "..#.#.#..",
    ".#..#..#.",
    "....#....",
];
const CODEX: [&str; 9] = [
    "..##.##..",
    ".#..#..#.",
    "#..#.#..#",
    "#.#...#.#",
    ".#.....#.",
    "#.#...#.#",
    "#..#.#..#",
    ".#..#..#.",
    "..##.##..",
];
const ANTIGRAVITY: [&str; 9] = [
    "....#....",
    "...###...",
    "...###...",
    "..##.##..",
    "..##.##..",
    ".##...##.",
    ".##...##.",
    "##.....##",
    "##.....##",
];
const RIE: [&str; 9] = [
    ".........",
    ".#######.",
    "#########",
    "##.###.##",
    "##.###.##",
    "#########",
    "#########",
    ".#######.",
    "...#.....",
];
const RING: [(u8, u8); 8] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (2, 1),
    (2, 2),
    (1, 2),
    (0, 2),
    (0, 1),
];

/// A loop that holds `at(tick)` for each of its `ticks` steps.
fn steps(ticks: usize, still: f32, at: impl Fn(usize) -> f32) -> Cycle {
    let n = ticks as f32;
    let mut stops = Vec::with_capacity(ticks * 2 + 2);
    // Samples land on whole ticks, so each value is held for half a tick on both sides.
    stops.push((0.0, at(0)));
    for tick in 0..ticks {
        let edge = (tick as f32 + 0.5) / n;
        stops.push((edge - 1e-4, at(tick)));
        stops.push((edge + 1e-4, at((tick + 1) % ticks)));
    }
    Cycle {
        period: n * TICK,
        phase: 0.0,
        stops: stops.leak(),
        still,
        fps: FPS,
    }
}

fn dot(x: f32, y: f32, size: f32, still: f32, cycle: Option<Cycle>) -> DotCycleDot {
    DotCycleDot {
        x,
        y,
        size,
        radius: 0.0,
        still,
        cycle,
    }
}

/// `mouth` is how far it is open, from 0 to 2.
fn glyph(rows: [&str; 9], mouth: usize) -> Dots {
    let open: &[(usize, usize)] = [&[][..], &[(4, 6)], &[(3, 6), (4, 6), (5, 6)]][mouth];
    let mut dots = Vec::new();
    for (y, line) in rows.iter().enumerate() {
        for (x, _) in line.bytes().enumerate().filter(|(_, c)| *c == b'#') {
            if !open.contains(&(x, y)) {
                dots.push(dot(x as f32 * 8.0, y as f32 * 8.0, 7.0, 1.0, None));
            }
        }
    }
    dots.leak()
}

static FACES: LazyLock<[Dots; 6]> = LazyLock::new(|| {
    [
        glyph(CLAUDE, 0),
        glyph(CODEX, 0),
        glyph(ANTIGRAVITY, 0),
        glyph(RIE, 0),
        glyph(RIE, 1),
        glyph(RIE, 2),
    ]
});

static MARKS: LazyLock<[Dots; 3]> = LazyLock::new(|| {
    let square = |cycle: Option<Cycle>| -> Dots {
        (0..9u8)
            .map(|i| {
                dot(
                    f32::from(i % 3) * 8.0,
                    f32::from(i / 3) * 8.0,
                    7.0,
                    1.0,
                    cycle,
                )
            })
            .collect::<Vec<_>>()
            .leak()
    };
    let ring = RING
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let cycle = steps(8, 1.0, |tick| 1.0 - 0.1 * ((tick + 8 - i) % 8) as f32);
            dot(
                f32::from(x) * 8.0,
                f32::from(y) * 8.0,
                7.0,
                1.0,
                Some(cycle),
            )
        })
        .collect::<Vec<_>>()
        .leak();
    let blink = steps(12, 1.0, |tick| if tick > 6 { 0.35 } else { 1.0 });
    [ring, square(Some(blink)), square(None)]
});

static WAITING: LazyLock<Dots> = LazyLock::new(|| {
    (0..3usize)
        .map(|i| {
            let cycle = steps(12, 1.0, |tick| {
                [1.0, 0.65, 0.3, 0.3][(tick / 3 + 4 - i) % 4]
            });
            dot(i as f32 * 8.0, 8.0, 4.0, 1.0, Some(cycle))
        })
        .collect::<Vec<_>>()
        .leak()
});

fn picture(size: f32, view: f32, color: Color, dots: Dots) -> El {
    el().size(size, size).dot_cycle(DotCycle {
        view,
        color,
        fps: FPS,
        dots,
        essential: false,
    })
}

/// `loudness` is that of the voice heard now, and opens rie's mouth.
pub fn avatar(face: Face, size: f32, loudness: u8, t: &Theme) -> El {
    let mouth = match loudness {
        0..=110 => 0,
        111..=185 => 1,
        _ => 2,
    };
    let (index, color) = match face {
        Face::Agent(agent) => (
            match agent {
                Agent::ClaudeCode => 0,
                Agent::Codex => 1,
                Agent::Antigravity => 2,
            },
            t.agent(agent),
        ),
        Face::Rie => (3 + mouth, t.rie),
    };
    picture(size, 72.0, color, FACES[index])
}

pub fn mark(mark: Mark, agent: Agent, t: &Theme) -> El {
    let (index, color) = match mark {
        Mark::Working => (0, t.agent(agent)),
        Mark::Waiting => (1, t.wait),
        Mark::Finished => (2, t.rest),
    };
    picture(12.0, 24.0, color, MARKS[index])
}

/// The loudness of the last moments, newest at the right. Silence is a flat line; a voice
/// reaches up and down from it.
pub fn wave(loudness: &VecDeque<u8>, t: &Theme) -> El {
    const ROWS: i32 = 5;
    let silent = State::LOUDNESS - loudness.len();
    let columns = std::iter::repeat_n(0, silent).chain(loudness.iter().copied());
    row().h(20.0).gap(1.0).children(columns.map(|loudness| {
        // In cells, on each side of the middle.
        let reach = f32::from(loudness) / 255.0 * (ROWS / 2) as f32;
        col().gap(1.0).children((0..ROWS).map(|y| {
            let lit = (reach - ((y - ROWS / 2).abs() - 1) as f32).clamp(0.0, 1.0);
            el().size(3.0, 3.0).fill(t.mic.alpha(lit))
        }))
    }))
}

pub fn waiting(t: &Theme) -> El {
    picture(20.0, 20.0, t.dim, *WAITING)
}
