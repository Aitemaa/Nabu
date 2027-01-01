use nabu_engine::printable;

use super::{BODY, SMALL, STRONG, Tone, View};
use crate::canvas::{Rect, Style};
use crate::dialog::{Answer, Dialog, RENAME_FIELDS};
use crate::state::{Access, Action, KEYS};
use crate::words::{count, name_of};

pub const RENAME_ROWS: usize = 8;
const TITLE: Style = Style::title(17.0, 26.0);
const TEXT: Style = Style::regular(13.5, 21.0);
const MOST_LINES: usize = 10;

const ACCESS_TEXT: [(&str, &str); 4] = [
    ("Not shared", "Agents cannot see this folder."),
    ("Look only", "Agents can list, search and read."),
    (
        "Ask me",
        "Agents can also propose changes. You decide about each.",
    ),
    (
        "Change without asking",
        "Changes happen at once. History can undo them.",
    ),
];

impl View<'_> {
    pub(super) fn dialog(&mut self) {
        let Some(dialog) = &self.ui.dialog else {
            return;
        };
        self.hits.clear();
        let all = Rect::new(0.0, 0.0, self.w, self.h);
        self.c.fill(all, 0.0, self.pal.scrim);
        let width = match dialog {
            Dialog::Rename { .. } | Dialog::Help => 620.0f32,
            _ => 460.0,
        };
        let width = width.min(self.w - 32.0);
        let inner = width - 48.0;
        let (title, lines) = self.dialog_text(dialog, inner);
        let text = lines.len() as f32 * TEXT.line;
        let body = match dialog {
            Dialog::Help => (KEYS.len().div_ceil(2)) as f32 * 24.0,
            Dialog::NewFolder { .. } => 34.0,
            Dialog::Rename { items, .. } => {
                62.0 + 14.0 + items.len().min(RENAME_ROWS) as f32 * 24.0
            }
            Dialog::Share { .. } => ACCESS_TEXT.len() as f32 * 50.0,
            _ => 0.0,
        };
        let problem = dialog.problem();
        let below = if dialog.fields().is_empty() {
            0.0
        } else {
            24.0
        };
        let gap = if lines.is_empty() || body == 0.0 {
            0.0
        } else {
            12.0
        };
        let height = 20.0 + 32.0 + text + gap + body + below + 18.0 + 30.0 + 20.0;
        let panel = Rect::new(
            ((self.w - width) / 2.0).round(),
            ((self.h - height) / 2.0).max(8.0).round(),
            width,
            height,
        );
        self.c.shadow(panel, 16.0, self.pal.shadow);
        self.c.fill(panel, 16.0, self.pal.panel);
        self.c.border(panel, 16.0, 1.0, self.pal.line_strong);
        let x = panel.x + 24.0;
        let mut y = panel.y + 20.0;
        let title = self.c.fit(&title, inner, TITLE);
        self.c.text(&title, x, y, TITLE, self.pal.text);
        y += 32.0;
        for line in &lines {
            self.c.text(line, x, y, TEXT, self.pal.muted);
            y += TEXT.line;
        }
        y += gap;
        let area = Rect::new(x, y, inner, body);
        match dialog {
            Dialog::Help => self.keys(area),
            Dialog::NewFolder { name, .. } => {
                let focused = self.has_focus(&Action::Input(0));
                self.field(area, name, focused);
                self.hit(area, Action::Input(0));
            }
            Dialog::Rename { scroll, .. } => self.renames(dialog, *scroll as usize, area),
            Dialog::Share { access, .. } => self.choices(*access, area),
            _ => {}
        }
        y += body;
        if let Some(problem) = problem.as_ref().filter(|_| below > 0.0) {
            let text = self.c.fit(problem, inner, SMALL);
            self.c.text(&text, x, y + 6.0, SMALL, self.pal.red_text);
        }
        let buttons = dialog.buttons();
        let last = buttons.len() - 1;
        let buttons = buttons
            .into_iter()
            .enumerate()
            .map(|(i, (label, answer))| {
                let look = if i == last { Tone::Lit } else { Tone::Line };
                let enabled = answer == Answer::Cancel || problem.is_none();
                (label, look, enabled, Action::Button(i))
            })
            .collect();
        let y = panel.bottom() - 50.0;
        self.buttons(panel.right() - 24.0, y, buttons);
    }

    fn dialog_text(&mut self, dialog: &Dialog, width: f32) -> (String, Vec<String>) {
        let (title, text) = match dialog {
            Dialog::Help => ("Keys".to_string(), Vec::new()),
            Dialog::Message { title, text } => (title.clone(), text.clone()),
            Dialog::NewFolder { folder, .. } => {
                (format!("New folder in {}", name_of(folder)), Vec::new())
            }
            Dialog::Rename { items, .. } => (
                format!("Rename {}", count(items.len(), "item")),
                vec!["{name} is the name it has, {n} a number.".to_string()],
            ),
            Dialog::Share { folder, .. } => (
                format!("Share {} with agents", name_of(folder)),
                vec![
                    "This also counts for the folders in it. Hidden files and keys stay out."
                        .into(),
                ],
            ),
            Dialog::Conflict { taken, folders, .. } => {
                let title = match &taken[..] {
                    [one] => format!("{} is already there", name_of(one)),
                    all => format!("{} are already there", count(all.len(), "item")),
                };
                let mut text: Vec<String> = Vec::new();
                if taken.len() > 1 {
                    let names: Vec<String> = taken.iter().take(3).map(|p| name_of(p)).collect();
                    let more = taken.len() - names.len();
                    let more = if more > 0 {
                        format!(" and {more} more")
                    } else {
                        String::new()
                    };
                    text.push(format!("{}{more}.", names.join(", ")));
                }
                text.push("Replace moves what is there to the trash.".to_string());
                if *folders {
                    text.push(
                        "Merge puts both folders together and keeps both files when names match."
                            .to_string(),
                    );
                }
                (title, text)
            }
        };
        let mut lines: Vec<String> = text
            .iter()
            .flat_map(|t| self.c.wrap(&printable(t), width, TEXT))
            .collect();
        if lines.len() > MOST_LINES {
            let more = lines.len() - MOST_LINES + 1;
            lines.truncate(MOST_LINES - 1);
            lines.push(format!("and {} more", count(more, "line")));
        }
        (title, lines)
    }

    fn keys(&mut self, area: Rect) {
        let half = KEYS.len().div_ceil(2);
        let column = area.w / 2.0;
        for (i, (key, what)) in KEYS.iter().enumerate() {
            let x = area.x + (i / half) as f32 * (column + 4.0);
            let y = area.y + (i % half) as f32 * 24.0;
            self.c
                .text(key, x, y, Style::medium(12.5, 24.0), self.pal.text);
            let text = self.c.fit(what, column - 138.0, SMALL);
            self.c
                .text(&text, x + 130.0, y, SMALL.lined(24.0), self.pal.muted);
        }
    }

    fn choices(&mut self, access: Option<Access>, area: Rect) {
        for (i, (label, text)) in ACCESS_TEXT.iter().enumerate() {
            let rect = Rect::new(area.x - 8.0, area.y + i as f32 * 50.0, area.w + 16.0, 48.0);
            let action = Action::Choice(i);
            let on = crate::state::ACCESS[i] == access;
            if self.is_hot(&action) || on {
                self.c.fill(rect, 9.0, self.pal.surface_2);
            }
            let dot = Rect::new(rect.x + 12.0, rect.y + 16.0, 16.0, 16.0);
            if on {
                self.c.fill(dot, 8.0, self.pal.lit);
                self.c.fill(dot.grow(-5.0), 3.0, self.pal.on_lit);
            } else {
                self.c.border(dot, 8.0, 1.0, self.pal.faint);
            }
            let x = rect.x + 40.0;
            self.c
                .text(label, x, rect.y + 5.0, STRONG.lined(20.0), self.pal.text);
            let text = self.c.fit(text, rect.w - 52.0, SMALL);
            self.c.text(&text, x, rect.y + 25.0, SMALL, self.pal.muted);
            self.focus_ring(rect, 9.0, &action);
            self.hit(rect, action);
        }
    }

    fn renames(&mut self, dialog: &Dialog, first: usize, area: Rect) {
        let fields = dialog.fields();
        let w = (area.w - 20.0) / fields.len() as f32;
        for (i, (field, label)) in fields.iter().zip(RENAME_FIELDS).enumerate() {
            let x = area.x + i as f32 * (w + 10.0);
            self.c.text(label, x, area.y, SMALL, self.pal.muted);
            let rect = Rect::new(x, area.y + 22.0, w, 32.0);
            let action = Action::Input(i);
            self.field(rect, field, self.has_focus(&action));
            self.hit(rect, action);
        }
        let all = dialog.renames();
        let half = area.w / 2.0;
        let style = BODY.lined(24.0);
        let rows = all.iter().skip(first).take(RENAME_ROWS);
        for (i, one) in rows.enumerate() {
            let y = area.y + 76.0 + i as f32 * 24.0;
            let old = self.c.fit_name(&one.old, half - 30.0, style);
            self.c.text(&old, area.x, y, style, self.pal.muted);
            self.c.icon(
                crate::icons::Icon::Arrow,
                area.x + half - 22.0,
                y + 5.0,
                14.0,
                self.pal.faint,
            );
            let color = if one.problem.is_some() {
                self.pal.red_text
            } else if one.changes() {
                self.pal.text
            } else {
                self.pal.faint
            };
            let new = self.c.fit_name(&one.new, half - 12.0, style);
            self.c.text(&new, area.x + half, y, style, color);
        }
        if all.len() > RENAME_ROWS {
            let list = Rect::new(
                area.x,
                area.y + 76.0,
                area.w + 14.0,
                RENAME_ROWS as f32 * 24.0,
            );
            let most = (all.len() - RENAME_ROWS) as f32 * 24.0;
            self.scroll_bar(list, first as f32 * 24.0, most);
        }
    }
}
