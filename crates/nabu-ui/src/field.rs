use std::ops::Range;

use crate::state::{Key, Press};

/// A line of text that is being typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    text: String,
    cursor: usize,
    anchor: usize,
}

/// What a key did to a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    Changed,
    Moved,
    Copy,
    Cut,
    Paste,
    Ignored,
}

impl Field {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            anchor: 0,
            text,
        }
    }

    /// Like `new`, with only the first `end` bytes selected.
    pub fn with_selection(text: impl Into<String>, end: usize) -> Self {
        Self {
            cursor: end,
            ..Self::new(text)
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn insert(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let range = self.selection();
        let at = range.start + clean.len();
        self.text.replace_range(range, &clean);
        (self.cursor, self.anchor) = (at, at);
    }

    pub fn press(&mut self, press: &Press) -> Typed {
        let word = press.control;
        let to = match press.key {
            Some(Key::Char('a')) if word => {
                (self.anchor, self.cursor) = (0, self.text.len());
                return Typed::Moved;
            }
            Some(Key::Char('c')) if word => return Typed::Copy,
            Some(Key::Char('x')) if word => return Typed::Cut,
            Some(Key::Char('v')) if word => return Typed::Paste,
            Some(Key::Backspace | Key::Delete) => {
                if self.selection().is_empty() {
                    self.cursor = self.step(press.key == Some(Key::Delete), word);
                }
                let was = self.text.len();
                self.insert("");
                return if self.text.len() == was {
                    Typed::Moved
                } else {
                    Typed::Changed
                };
            }
            Some(Key::Left) if !press.shift && !self.selection().is_empty() => {
                self.selection().start
            }
            Some(Key::Right) if !press.shift && !self.selection().is_empty() => {
                self.selection().end
            }
            Some(Key::Left) => self.step(false, word),
            Some(Key::Right) => self.step(true, word),
            Some(Key::Home) => 0,
            Some(Key::End) => self.text.len(),
            _ => match press.text.filter(|c| !c.is_control()) {
                Some(c) if !press.control && !press.alt => {
                    self.insert(c.encode_utf8(&mut [0; 4]));
                    return Typed::Changed;
                }
                _ => return Typed::Ignored,
            },
        };
        self.cursor = to;
        if !press.shift {
            self.anchor = to;
        }
        Typed::Moved
    }

    pub fn place(&mut self, at: usize, extend: bool) {
        self.cursor = at.min(self.text.len());
        if !extend {
            self.anchor = self.cursor;
        }
    }

    fn step(&self, forward: bool, word: bool) -> usize {
        let is_word = |c: &char| c.is_alphanumeric();
        let length = |chars: &mut dyn Iterator<Item = char>| {
            if !word {
                return chars.next().map_or(0, char::len_utf8);
            }
            let mut in_word = false;
            chars
                .take_while(|c| {
                    let goes_on = !in_word || is_word(c);
                    in_word |= is_word(c);
                    goes_on
                })
                .map(char::len_utf8)
                .sum()
        };
        if forward {
            self.cursor + length(&mut self.text[self.cursor..].chars())
        } else {
            self.cursor - length(&mut self.text[..self.cursor].chars().rev())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key) -> Press {
        Press {
            key: Some(key),
            ..Press::default()
        }
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut field = Field::with_selection("photo.jpg", 5);
        for c in "né".chars() {
            field.press(&Press {
                text: Some(c),
                ..Press::default()
            });
        }
        assert_eq!(field.text(), "né.jpg");
        assert_eq!(field.press(&key(Key::Backspace)), Typed::Changed);
        assert_eq!((field.text(), field.cursor()), ("n.jpg", 1));
    }

    #[test]
    fn control_moves_by_words() {
        let mut field = Field::new("one two-three");
        let control = |k| Press {
            control: true,
            ..key(k)
        };
        field.press(&key(Key::End));
        field.press(&control(Key::Left));
        assert_eq!(field.cursor(), 8);
        field.press(&control(Key::Backspace));
        assert_eq!(field.text(), "one three");
        field.press(&control(Key::Right));
        assert_eq!(field.cursor(), 9);
        field.press(&control(Key::Char('a')));
        assert_eq!(field.selected(), "one three");
    }
}
