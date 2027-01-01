//! Turns key codes into characters for the user's own layout, from the keymap the desktop sends.

use std::collections::HashMap;

use nabu_ui::Key;

const SHIFT: u32 = 1;
const LOCK: u32 = 1 << 1;
const NUM_LOCK: u32 = 1 << 4;
const LEVEL3: u32 = 1 << 7;

/// Symbol names and their code points.
const SYMBOLS: &str = include_str!("symbols.txt");

/// What accent keys make: the accent alone, then pairs of a letter and the letter with the accent.
const ACCENTS: &str = include_str!("accents.txt");

/// US layout by key code, for keymaps that cannot be read and for shortcuts on other scripts.
const US_ROWS: [(u32, &str, &str); 4] = [
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
];

fn us_char(code: u32, shift: bool) -> Option<char> {
    if code == 57 {
        return Some(' ');
    }
    US_ROWS.iter().find_map(|(first, plain, shifted)| {
        let i = code.checked_sub(*first)? as usize;
        (if shift { shifted } else { plain }).chars().nth(i)
    })
}

/// Keys without a character: name, symbol number and key code.
const SPECIAL: [(&str, u32, u32, Key); 28] = [
    ("Escape", 0xff1b, 1, Key::Escape),
    ("Return", 0xff0d, 28, Key::Enter),
    ("KP_Enter", 0xff8d, 96, Key::Enter),
    ("Tab", 0xff09, 15, Key::Tab),
    ("ISO_Left_Tab", 0xfe20, 0, Key::Tab),
    ("space", 0x20, 57, Key::Space),
    ("BackSpace", 0xff08, 14, Key::Backspace),
    ("Delete", 0xffff, 111, Key::Delete),
    ("KP_Delete", 0xff9f, 0, Key::Delete),
    ("Left", 0xff51, 105, Key::Left),
    ("KP_Left", 0xff96, 0, Key::Left),
    ("Right", 0xff53, 106, Key::Right),
    ("KP_Right", 0xff98, 0, Key::Right),
    ("Up", 0xff52, 103, Key::Up),
    ("KP_Up", 0xff97, 0, Key::Up),
    ("Down", 0xff54, 108, Key::Down),
    ("KP_Down", 0xff99, 0, Key::Down),
    ("Home", 0xff50, 102, Key::Home),
    ("KP_Home", 0xff95, 0, Key::Home),
    ("End", 0xff57, 107, Key::End),
    ("KP_End", 0xff9c, 0, Key::End),
    ("Prior", 0xff55, 104, Key::PageUp),
    ("KP_Prior", 0xff9a, 0, Key::PageUp),
    ("Next", 0xff56, 109, Key::PageDown),
    ("KP_Next", 0xff9b, 0, Key::PageDown),
    ("Menu", 0xff67, 127, Key::Menu),
    ("KP_Space", 0xff80, 0, Key::Space),
    ("KP_Tab", 0xff89, 0, Key::Tab),
];

fn special(name: &str) -> Option<Key> {
    let function = || name.strip_prefix('F')?.parse().ok().map(Key::F);
    let known = SPECIAL.iter().find(|(n, ..)| *n == name);
    known.map(|s| s.3).or_else(function)
}

fn special_code(code: u32) -> Option<Key> {
    match code {
        0 => None,
        59..=68 => Some(Key::F((code - 58) as u8)),
        87 | 88 => Some(Key::F((code - 76) as u8)),
        _ => SPECIAL.iter().find(|s| s.2 == code).map(|s| s.3),
    }
}

/// Some keymaps write `0xff1b` instead of `Escape`.
fn canonical(name: &str) -> String {
    let number = name.strip_prefix("0x");
    let Some(number) = number.and_then(|n| u32::from_str_radix(n, 16).ok()) else {
        return name.to_string();
    };
    if let Some((known, ..)) = SPECIAL.iter().find(|s| s.1 == number) {
        return (*known).to_string();
    }
    match number {
        0 => "NoSymbol".to_string(),
        0x21..=0xff => format!("U{number:x}"),
        0xffaa..=0xffaf => format!("U{:x}", number - 0xffaa + 0x2a),
        0xffb0..=0xffb9 => format!("KP_{}", number - 0xffb0),
        0xffbe..=0xffc9 => format!("F{}", number - 0xffbd),
        0x0100_0100.. => format!("U{:x}", number - 0x0100_0000),
        _ => "VoidSymbol".to_string(),
    }
}

fn symbol_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c);
    }
    let known = SYMBOLS.lines().find_map(|line| {
        let code = line.strip_prefix(name)?.strip_prefix(' ')?;
        u32::from_str_radix(code, 16).ok()
    });
    let code = known.or_else(|| u32::from_str_radix(name.strip_prefix('U')?, 16).ok());
    code.and_then(char::from_u32).filter(|c| !c.is_control())
}

/// The accent on its own, and the letters it makes.
fn accent(name: &str) -> Option<(char, &'static str)> {
    let rest = ACCENTS
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))?;
    let (alone, letters) = rest.split_once(' ')?;
    Some((alone.chars().next()?, letters))
}

/// The key for shortcuts and the character it types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typed {
    pub key: Option<Key>,
    pub text: Option<char>,
}

#[derive(Debug, Default)]
pub struct Keymap {
    /// Symbol names by key code, layout and level.
    keys: HashMap<u32, Vec<Vec<String>>>,
    accent: Option<(char, &'static str)>,
}

impl Keymap {
    /// Reads the keymap as text. What it does not know is left out.
    pub fn parse(text: &str) -> Self {
        let mut codes: HashMap<&str, u32> = HashMap::new();
        let mut map = Self::default();
        let split = text.find("xkb_symbols").unwrap_or(text.len());
        for item in text[..split].split(';') {
            let Some((left, right)) = item.rsplit_once('=') else {
                continue;
            };
            let name = left.rfind('<').zip(left.rfind('>'));
            if let (Some((a, b)), Ok(code)) = (name, right.trim().parse::<u32>())
                && a < b
                && !left.contains("alias")
            {
                codes.insert(&left[a + 1..b], code);
            }
        }
        let mut rest = &text[split..];
        while let Some(at) = rest.find("key <") {
            rest = &rest[at + 5..];
            let (Some(end), Some(open)) = (rest.find('>'), rest.find('{')) else {
                break;
            };
            let Some(&code) = codes.get(&rest[..end]) else {
                continue;
            };
            let body = &rest[open + 1..];
            let close = body.find("};").unwrap_or(body.len());
            let groups = symbol_groups(&body[..close]);
            if code >= 8 && !groups.is_empty() {
                map.keys.insert(code - 8, groups);
            }
            rest = &body[close..];
        }
        map
    }

    /// What a key types, where an accent waits for the letter after it.
    pub fn press(&mut self, code: u32, mods: u32, group: u32) -> Typed {
        if let Some(name) = self.symbol(code, mods, group)
            && name.starts_with("dead_")
        {
            let new = accent(name);
            let old = std::mem::replace(&mut self.accent, new);
            let twice = old.filter(|old| new.is_some_and(|new| new.0 == old.0));
            if twice.is_some() {
                self.accent = None;
            }
            return Typed {
                key: None,
                text: twice.map(|t| t.0),
            };
        }
        let typed = self.plain(code, mods, group);
        let Some(letter) = typed.text else {
            return typed;
        };
        let Some((alone, letters)) = self.accent.take() else {
            return typed;
        };
        if letter == ' ' {
            return Typed {
                key: None,
                text: Some(alone),
            };
        }
        let mut pairs = letters.chars();
        while let (Some(from), Some(to)) = (pairs.next(), pairs.next()) {
            if from == letter {
                return Typed {
                    text: Some(to),
                    ..typed
                };
            }
        }
        typed
    }

    fn symbol(&self, code: u32, mods: u32, group: u32) -> Option<&str> {
        let groups = self.keys.get(&code)?;
        let symbols = &groups[group as usize % groups.len()];
        let shift = mods & SHIFT != 0;
        let up = if symbols.iter().any(|s| s.starts_with("KP_")) {
            mods & NUM_LOCK != 0 && !shift
        } else {
            shift
        };
        let level = up as usize + 2 * (mods & LEVEL3 != 0) as usize;
        [level, up as usize, 0]
            .into_iter()
            .find_map(|l| symbols.get(l).filter(|s| *s != "NoSymbol"))
            .map(String::as_str)
    }

    fn plain(&self, code: u32, mods: u32, group: u32) -> Typed {
        let shift = mods & SHIFT != 0;
        let Some(name) = self.symbol(code, mods, group) else {
            let text = us_char(code, shift).filter(|_| !self.keys.contains_key(&code));
            return Typed {
                key: special_code(code).or(text.map(|c| Key::Char(c.to_ascii_lowercase()))),
                text: text.filter(|_| self.keys.is_empty()),
            };
        };
        let mut text = symbol_char(name);
        if mods & LOCK != 0
            && let Some(c) = text.filter(|c| c.is_alphabetic())
        {
            text = if shift {
                c.to_lowercase().next()
            } else {
                c.to_uppercase().next()
            };
        }
        let shortcut = match text {
            Some(c) if c.is_ascii() => Some(c),
            Some(c) if c.is_alphabetic() => us_char(code, shift),
            _ => None,
        };
        Typed {
            key: special(name).or(shortcut.map(|c| Key::Char(c.to_ascii_lowercase()))),
            text,
        }
    }

    /// Forgets an accent that still waits for its letter.
    pub fn forget(&mut self) {
        self.accent = None;
    }
}

/// The symbols of one key, without `[Group1]` indexes and lists of actions.
fn symbol_groups(body: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(open) = body[pos..].find('[').map(|i| pos + i) {
        let Some(close) = body[open..].find(']').map(|i| open + i) else {
            break;
        };
        let index = body[close + 1..].trim_start().starts_with('=');
        let label = body[..open].rsplit(',').next().unwrap_or("");
        if !index && !label.contains("actions") {
            let list = body[open + 1..close].split(',');
            out.push(list.map(|s| canonical(s.trim())).collect());
        }
        pos = close + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
xkb_keymap {
xkb_keycodes "(unnamed)" {
    minimum = 8;
    <ESC> = 9; <AE08> = 17; <AD01> = 24; <AC10> = 47; <CAPS> = 66; <KP7> = 79; <BKSL> = 51;
    <AC11> = 48; <FK02> = 68; <AD03> = 26;
    alias <AB00> = <ESC>;
};
xkb_types "x" { type "ONE_LEVEL" { modifiers= none; level_name[1]= "Any"; }; };
xkb_symbols "de+ru" {
    name[Group1]="German";
    key <ESC> { [ Escape ] };
    key <AE08> { type= "FOUR_LEVEL", symbols[Group1]= [ 8, parenleft, bracketleft, less ],
                 symbols[Group2]= [ 8, asterisk ] };
    key <AD01> { symbols[Group1]= [ a, A ], symbols[Group2]= [ Cyrillic_shorti, Cyrillic_SHORTI ] };
    key <AC10> { [ odiaeresis, Odiaeresis ] };
    key <AC11> { [ dead_acute, dead_grave ] };
    key <AD03> { [ e, E ] };
    key <FK02> { [ F2 ] };
    key <CAPS> { [ Escape, Caps_Lock ] };
    key <KP7> { [ KP_Home, KP_7 ] };
    key <BKSL> { [ 0x10020ac, U2122 ] };
    modifier_map Shift { <ESC> };
};
};"#;

    #[test]
    fn layouts_levels_and_moved_keys() {
        let mut m = Keymap::parse(SAMPLE);
        assert_eq!(m.press(16, 0, 0).key, Some(Key::Char('a')));
        assert_eq!(m.press(16, SHIFT, 0).text, Some('A'));
        assert_eq!(m.press(16, LOCK, 0).text, Some('A'));
        assert_eq!(m.press(9, LEVEL3, 0).key, Some(Key::Char('[')));
        assert_eq!(m.press(9, SHIFT, 1).text, Some('*'));
        assert_eq!(m.press(58, 0, 0).key, Some(Key::Escape));
        assert_eq!(m.press(60, 0, 0).key, Some(Key::F(2)));
        assert_eq!(m.press(71, NUM_LOCK, 0).text, Some('7'));
        assert_eq!(m.press(71, 0, 0).key, Some(Key::Home));
        assert_eq!(m.press(39, 0, 0).text, Some('ö'));
        assert_eq!(m.press(43, 0, 0).text, Some('€'));
        assert_eq!(m.press(43, SHIFT, 0).text, Some('™'));
    }

    #[test]
    fn other_scripts_type_their_letters_and_keep_the_shortcuts() {
        let mut m = Keymap::parse(SAMPLE);
        let typed = m.press(16, 0, 1);
        assert_eq!((typed.key, typed.text), (Some(Key::Char('q')), Some('й')));
        assert_eq!(m.press(16, SHIFT, 1).text, Some('Й'));
    }

    #[test]
    fn accents_wait_for_their_letter() {
        let mut m = Keymap::parse(SAMPLE);
        let none = Typed {
            key: None,
            text: None,
        };
        assert_eq!(m.press(40, 0, 0), none);
        assert_eq!(m.press(18, 0, 0).text, Some('é'));
        assert_eq!(m.press(18, 0, 0).text, Some('e'));
        m.press(40, SHIFT, 0);
        assert_eq!(m.press(18, SHIFT, 0).text, Some('È'));
        m.press(40, 0, 0);
        assert_eq!(m.press(40, 0, 0).text, Some('´'));
        assert_eq!(m.press(18, 0, 0).text, Some('e'));
    }

    #[test]
    fn symbols_written_as_numbers() {
        let press = |symbol: &str| {
            let text = format!("<K1> = 9; xkb_symbols {{ key <K1> {{ [ {symbol} ] }}; }};");
            let typed = Keymap::parse(&text).press(1, 0, 0);
            (typed.key, typed.text)
        };
        assert_eq!(press("0x6d"), (Some(Key::Char('m')), Some('m')));
        assert_eq!(press("0xff1b"), (Some(Key::Escape), None));
        assert_eq!(press("0xffbf"), (Some(Key::F(2)), None));
        assert_eq!(press("0x20"), (Some(Key::Space), Some(' ')));
        assert_eq!(press("0xffb7").1, Some('7'));
        assert_eq!(press("0xffe1"), (None, None));
        assert_eq!(press("0x10020ac").1, Some('€'));
    }

    #[test]
    fn without_a_keymap_it_is_a_us_keyboard() {
        let mut m = Keymap::parse("garbage { [");
        assert_eq!(m.press(53, SHIFT, 0).key, Some(Key::Char('?')));
        assert_eq!(m.press(44, 0, 0).text, Some('z'));
        assert_eq!(m.press(105, 0, 0).key, Some(Key::Left));
        assert_eq!(m.press(13, 0, 0).key, Some(Key::Char('=')));
    }
}
