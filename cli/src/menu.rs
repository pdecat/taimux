//! A menu drawn on the screen the picker handed over: `↑` and `↓` move, `←` and
//! `→` go through what a line offers, `Enter` picks.
//!
//! The prompts in `act` read ONE key and are done, in raw mode for just that
//! read. A menu that is moved in reads many, and has to hold raw mode in between:
//! let go of, the terminal echoes an arrow as `^[[B` over the menu and keeps it
//! from the next read until somebody presses Enter.

use std::io::{Read, Write};

use crate::act::{decode_key, Pressed};

/// One line of a menu.
pub struct Line {
    /// The key that picks it outright, whatever line is highlighted.
    pub key: char,
    pub name: String,
    /// What it offers, each as the value picking it gives and what is said for
    /// it beside the name. One for most lines, and never none.
    pub offers: Vec<(String, String)>,
    /// The one shown.
    pub at: usize,
}

impl Line {
    pub fn new(key: char, name: &str, value: &str, note: &str) -> Line {
        Line {
            key,
            name: name.to_string(),
            offers: vec![(value.to_string(), note.to_string())],
            at: 0,
        }
    }

    pub fn value(&self) -> &str {
        &self.offers[self.at].0
    }
}

pub struct Menu {
    pub title: String,
    /// What it is about, over the lines. Empty for nothing.
    pub intro: String,
    /// At least one.
    pub lines: Vec<Line>,
    pub footer: String,
    /// The line highlighted.
    pub on: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The value of the line picked, at the offer it showed.
    Picked(String),
    Cancelled,
    /// No terminal to ask on. Nothing waited.
    Unreadable,
}

/// The digit of a line, by its place: the first nine have one.
pub fn digit(i: usize) -> char {
    char::from_digit(i as u32 + 1, 10).unwrap_or(' ')
}

/// The keys in one read. A key held down, or pressed again while the menu was
/// being drawn, arrives with the one before it, and reading only the first would
/// lose the rest.
fn keys(mut b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let n = match b {
            // SS3: F1 to F4, and the arrows of a terminal in application mode
            [0x1b, b'O', _, ..] => 3,
            // CSI: up to its final byte
            [0x1b, b'[', rest @ ..] => {
                2 + rest
                    .iter()
                    .position(|c| (0x40..=0x7e).contains(c))
                    .map_or(rest.len(), |i| i + 1)
            }
            _ => 1,
        };
        let (key, rest) = b.split_at(n);
        out.push(key);
        b = rest;
    }
    out
}

impl Menu {
    /// What one key does: an answer, or `None` when it only moved something.
    ///
    /// Anything that is not a key of the menu cancels, as on every other screen
    /// here, so a menu opened by mistake is left by whatever is pressed next.
    fn press(&mut self, key: &[u8]) -> Option<Answer> {
        let n = self.lines.len();
        let line = &mut self.lines[self.on];
        let picked = match key {
            [0x1b, b'[' | b'O', way @ b'A'..=b'D'] => {
                match way {
                    // round the ends, as in the picker
                    b'A' => self.on = (self.on + n - 1) % n,
                    b'B' => self.on = (self.on + 1) % n,
                    // but not here: what a line offers is a scale
                    b'C' => line.at = (line.at + 1).min(line.offers.len() - 1),
                    _ => line.at = line.at.saturating_sub(1),
                }
                return None;
            }
            _ => match decode_key(key) {
                Pressed::Key('\r' | '\n') => Some(self.on),
                Pressed::Key(c) => self.lines.iter().position(|l| l.key == c),
                Pressed::F(f) => self
                    .lines
                    .iter()
                    .position(|l| char::from_digit(f.into(), 10) == Some(l.key)),
                Pressed::Unreadable => None,
            },
        };
        Some(picked.map_or(Answer::Cancelled, |i| {
            Answer::Picked(self.lines[i].value().to_string())
        }))
    }

    fn draw(&self) -> String {
        let wide = self.lines.iter().map(|l| l.name.chars().count()).max();
        let wide = wide.unwrap_or(0).max(16);
        let mut s = format!("\x1b[1m{}\x1b[0m\n\n", self.title);
        if !self.intro.is_empty() {
            s.push_str(&format!("{}\n\n", self.intro));
        }
        for (i, l) in self.lines.iter().enumerate() {
            let on = i == self.on;
            let note = &l.offers[l.at].1;
            // The marks say there is more that way, on the line the arrows move.
            let less = if on && l.at > 0 { '‹' } else { ' ' };
            let more = if on && l.at + 1 < l.offers.len() {
                '›'
            } else {
                ' '
            };
            s.push_str(&format!(
                "  {} \x1b[1m{}\x1b[0m  {}{:<wide$}\x1b[0m {} {}{}\x1b[0m {}\n",
                if on { '▶' } else { ' ' },
                l.key,
                if on { "\x1b[1m" } else { "" },
                l.name,
                less,
                if on { "" } else { "\x1b[90m" },
                note,
                more
            ));
        }
        s.push_str(&format!("\n{}\n", self.footer));
        s
    }

    /// Draw the menu and see it answered.
    pub fn ask(&mut self) -> Answer {
        let mut out = std::io::stdout();
        // Raw mode takes the carriage return out of a line end, and each line is
        // wiped to its end and the screen below it, rather than all of it first,
        // which flickers on every press.
        let mut show = |m: &Menu| {
            let s = m.draw().replace('\n', "\x1b[K\r\n");
            let _ = write!(out, "\x1b[H{}\x1b[J", s);
            let _ = out.flush();
        };
        let Ok(mut tty) = std::fs::File::open("/dev/tty") else {
            show(self);
            return Answer::Unreadable;
        };
        let _raw = Raw::hold();
        loop {
            show(self);
            let mut b = [0u8; 64];
            let got = match tty.read(&mut b) {
                Ok(n) if n > 0 => &b[..n],
                _ => return Answer::Unreadable,
            };
            if let Some(a) = keys(got).into_iter().find_map(|k| self.press(k)) {
                return a;
            }
        }
    }
}

/// Raw mode and a hidden cursor, for as long as this lives: every way out of a
/// menu has to give both back.
struct Raw(bool);

impl Raw {
    fn hold() -> Raw {
        print!("\x1b[?25l");
        Raw(crossterm::terminal::enable_raw_mode().is_ok())
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        if self.0 {
            let _ = crossterm::terminal::disable_raw_mode();
        }
        print!("\x1b[?25h");
        let _ = std::io::stdout().flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Menu {
        let mut two = Line::new('2', "two", "two", "as it is");
        two.offers.push(("two/low".into(), "low".into()));
        two.offers.push(("two/high".into(), "high".into()));
        Menu {
            title: "which?".into(),
            intro: String::new(),
            lines: vec![
                Line::new('1', "one", "one", ""),
                two,
                Line::new('t', "type another", "", ""),
            ],
            footer: String::new(),
            on: 0,
        }
    }

    /// Everything typed, as one read, and what it came to.
    fn typed(bytes: &[u8]) -> (Menu, Option<Answer>) {
        let mut m = menu();
        let a = keys(bytes).into_iter().find_map(|k| m.press(k));
        (m, a)
    }

    fn picks(bytes: &[u8]) -> String {
        match typed(bytes).1 {
            Some(Answer::Picked(v)) => v,
            other => panic!("{bytes:?} gave {other:?}"),
        }
    }

    #[test]
    fn arrows_move_and_enter_picks() {
        assert_eq!(picks(b"\r"), "one");
        assert_eq!(picks(b"\x1b[B\r"), "two");
        assert_eq!(picks(b"\x1b[B\x1b[C\r"), "two/low");
        assert_eq!(picks(b"\x1b[B\x1b[C\x1b[C\x1b[D\r"), "two/low");
        // a terminal in application mode spells them otherwise
        assert_eq!(picks(b"\x1bOB\x1bOC\r"), "two/low");
        // round the ends one way, stopping at them the other
        assert_eq!(typed(b"\x1b[A").0.on, 2);
        assert_eq!(typed(b"\x1b[A\x1b[B").0.on, 0);
        assert_eq!(picks(b"\x1b[B\x1b[C\x1b[C\x1b[C\x1b[C\r"), "two/high");
        assert_eq!(picks(b"\x1b[B\x1b[D\r"), "two");
        // and a line with one thing to offer has nowhere to go
        assert_eq!(picks(b"\x1b[C\x1b[D\r"), "one");
        assert_eq!(typed(b"\x1b[B\x1b[C").1, None);
    }

    /// The keys that answered it before there was anything to move in, a line at
    /// what it shows.
    #[test]
    fn a_line_is_picked_outright_by_its_key() {
        assert_eq!(picks(b"2"), "two");
        assert_eq!(picks(b"\x1bOQ"), "two", "F2");
        assert_eq!(picks(b"t"), "");
        assert_eq!(picks(b"\x1b[B\x1b[C\x1b[A2"), "two/low");
    }

    #[test]
    fn anything_else_cancels() {
        // Esc, a digit with no line, a letter, F5, Page Down, shift and up
        for b in [
            &b"\x1b"[..],
            b"3",
            b"q",
            b"\x1b[15~",
            b"\x1b[6~",
            b"\x1b[1;2A",
        ] {
            assert_eq!(typed(b).1, Some(Answer::Cancelled), "{b:?}");
        }
    }

    #[test]
    fn a_read_is_cut_into_its_keys() {
        assert_eq!(
            keys(b"\x1b[A\x1bOB2\x1b[15~\r"),
            [&b"\x1b[A"[..], b"\x1bOB", b"2", b"\x1b[15~", b"\r"]
        );
        assert_eq!(keys(b"\x1b"), [b"\x1b"]);
        assert_eq!(keys(b"\x1b[1"), [b"\x1b[1"], "cut short");
        assert!(keys(b"").is_empty());
    }

    /// The marks are on the highlighted line alone, and only where there is more.
    #[test]
    fn the_line_shows_which_way_there_is_more() {
        let line = |b: &[u8], name: &str| {
            let s = typed(b).0.draw();
            s.lines().find(|l| l.contains(name)).unwrap().to_string()
        };
        assert!(line(b"\x1b[B", "two").contains('›') && !line(b"\x1b[B", "two").contains('‹'));
        let mid = line(b"\x1b[B\x1b[C", "two");
        assert!(mid.contains('‹') && mid.contains('›') && mid.contains("low"));
        assert!(!line(b"", "two").contains('›'));
        assert!(line(b"", "one").contains('▶') && !line(b"", "two").contains('▶'));
    }
}
