use nabu_engine::{Batch, State, StepState, printable};

use super::{BODY, SMALL, STRONG, Tone, View};
use crate::canvas::{Rect, Style};
use crate::icons::Icon;
use crate::log::{Line, Spot, in_words};
use crate::state::{Action, Page, Ui};
use crate::words::{count, when};

impl View<'_> {
    pub(super) fn log(&mut self, area: Rect) {
        let lines = self.ui.log_lines();
        if lines.is_empty() {
            return self.empty_log(area);
        }
        let mut y = area.y + 12.0 - self.ui.log().scroll;
        for line in &lines {
            let h = line.height();
            let rect = Rect::new(area.x + 10.0, y, area.w - 20.0, h);
            y += h;
            if rect.bottom() < area.y || rect.y > area.bottom() {
                continue;
            }
            match line {
                Line::Head(i) if self.ui.page == Page::History => self.batch_head(*i, rect),
                Line::Head(i) => self.proposal_head(*i, rect),
                Line::Group(name) => {
                    let text = self.c.fit(name, rect.w - 80.0, SMALL);
                    let style = SMALL.lined(h);
                    self.c
                        .text(&text, rect.x + 42.0, rect.y + 3.0, style, self.pal.faint);
                }
                Line::Step(spot) => self.step(*spot, rect),
                Line::More(n) => {
                    let text = format!("and {} more", count(*n, "change"));
                    let style = BODY.lined(h);
                    self.c
                        .text(&text, rect.x + 42.0, rect.y, style, self.pal.faint);
                }
                Line::Space => {}
            }
        }
        self.scroll_bar(area, self.ui.log().scroll, self.ui.most_log_scroll);
    }

    fn empty_log(&mut self, area: Rect) {
        let middle = area.x + area.w / 2.0;
        let y = area.y + area.h / 2.0 - 46.0;
        let (title, text) = if self.ui.page == Page::History {
            if self.ui.batches.is_none() {
                return;
            }
            (
                "Nothing changed yet",
                "Every change you or an agent makes is listed here, and can be undone.",
            )
        } else if self.ui.shares.is_empty() {
            (
                "No proposals",
                "Agents can only see folders you share. Open one and choose Share with agents.",
            )
        } else {
            (
                "No proposals",
                "When an agent wants to change files, you decide here.",
            )
        };
        let style = Style::title(16.0, 26.0);
        self.c.text_center(title, middle, y, style, self.pal.text);
        let style = Style::regular(13.5, 21.0);
        for (i, line) in self
            .c
            .wrap(text, area.w.min(420.0), style)
            .iter()
            .enumerate()
        {
            let y = y + 30.0 + i as f32 * style.line;
            self.c.text_center(line, middle, y, style, self.pal.muted);
        }
    }

    fn head_back(&mut self, entry: usize, rect: Rect, is_open: bool) {
        let spot = Spot { entry, step: None };
        let action = Action::Spot(spot);
        if self.is_hot(&action) {
            self.c.fill(rect, 10.0, self.pal.surface);
        }
        if self.ui.log().cursor == spot && self.ui.focus.is_none() {
            self.c.border(rect, 10.0, 1.0, self.pal.line_strong);
        }
        let (icon, x) = (
            if is_open { Icon::Down } else { Icon::Forward },
            rect.x + 12.0,
        );
        if is_open {
            self.c.icon(icon, x, rect.y + 20.0, 16.0, self.pal.muted);
        } else {
            self.c
                .icon(Icon::History, x, rect.y + 20.0, 16.0, self.pal.faint);
        }
        self.hit(rect, action);
    }

    fn head_text(&mut self, rect: Rect, right: f32, title: &str, detail: &str) {
        let x = rect.x + 42.0;
        let title = self.c.fit(title, right - x - 16.0, STRONG);
        self.c
            .text(&title, x, rect.y + 8.0, STRONG.lined(21.0), self.pal.text);
        let detail = self.c.fit(detail, right - x - 16.0, SMALL);
        self.c
            .text(&detail, x, rect.y + 29.0, SMALL, self.pal.muted);
    }

    fn proposal_head(&mut self, i: usize, rect: Rect) {
        let proposal = &self.ui.proposals[i];
        let is_open = self.ui.proposal_log.open.contains(&proposal.id);
        self.head_back(i, rect, is_open);
        let kept = self.ui.kept(proposal);
        let free = self.ui.job.is_none();
        let verb = if proposal.is_undo {
            "Put back"
        } else {
            "Apply"
        };
        let buttons = vec![
            ("Dismiss".to_string(), Tone::Line, free, Action::Dismiss(i)),
            (
                format!("{verb} {}", count(kept, "change")),
                Tone::Lit,
                free && kept > 0,
                Action::Apply(i),
            ),
        ];
        let right = self.buttons(rect.right() - 12.0, rect.y + 13.0, buttons);
        let title = match printable(&proposal.title) {
            title if title.trim().is_empty() => crate::words::describe(&proposal.steps),
            title => title,
        };
        let at = when((self.ui.local)(proposal.at), self.ui.now);
        let what = if proposal.is_undo {
            "wants to undo its changes"
        } else {
            "wants to do this"
        };
        let detail = format!("{} {what}, {at}", printable(&proposal.who));
        self.head_text(rect, right, &title, &detail);
    }

    fn batch_head(&mut self, i: usize, rect: Rect) {
        let Some(batch) = self.ui.batches.as_ref().and_then(|b| b.get(i)) else {
            return;
        };
        let is_open = self.ui.history_log.open.contains(&batch.id);
        self.head_back(i, rect, is_open);
        let mut right = rect.right() - 12.0;
        if batch.can_undo() {
            let free = self.ui.job.is_none();
            let undo = vec![("Undo".to_string(), Tone::Line, free, Action::UndoBatch(i))];
            right = self.buttons(right, rect.y + 13.0, undo);
        }
        let mut detail = format!(
            "{}, {}",
            printable(&batch.who),
            when((self.ui.local)(batch.at), self.ui.now)
        );
        if let Some(state) = state_text(batch) {
            detail = format!("{detail}, {state}");
        }
        self.head_text(rect, right, &Ui::batch_title(batch), &detail);
    }

    fn step(&mut self, spot: Spot, rect: Rect) {
        let Some(at) = spot.step else { return };
        let action = Action::Spot(spot);
        let back = Rect::new(rect.x + 30.0, rect.y, rect.w - 30.0, rect.h);
        if self.is_hot(&action) {
            self.c.fill(back, 7.0, self.pal.surface);
        }
        if self.ui.log().cursor == spot && self.ui.focus.is_none() {
            self.c.border(back, 7.0, 1.0, self.pal.line_strong);
        }
        let (op, mark) = if self.ui.page == Page::History {
            let Some((op, state)) = self
                .ui
                .batches
                .as_ref()
                .and_then(|b| b.get(spot.entry)?.steps.get(at))
            else {
                return;
            };
            (op, Some(state))
        } else {
            let Some(op) = self.ui.proposals[spot.entry].steps.get(at) else {
                return;
            };
            (op, None)
        };
        let is_out = self.ui.is_left_out(spot);
        let x = rect.x + 42.0;
        let mut text_x = x;
        if mark.is_none() && !self.ui.proposals[spot.entry].is_undo {
            let side = Rect::new(x, rect.y + 5.0, 16.0, 16.0);
            if is_out {
                self.c.border(side, 4.0, 1.0, self.pal.faint);
            } else {
                self.c.fill(side, 4.0, self.pal.lit);
                self.c
                    .icon(Icon::Check, x + 2.0, rect.y + 7.0, 12.0, self.pal.on_lit);
            }
            text_x += 26.0;
        }
        let (name, how) = in_words(op, &self.ui.home);
        let (strong, quiet) = if is_out || matches!(mark, Some(StepState::Undone)) {
            (self.pal.faint, self.pal.faint)
        } else {
            (self.pal.text, self.pal.muted)
        };
        let style = BODY.lined(rect.h);
        let space = rect.right() - 12.0 - text_x;
        let name = self.c.fit_name(&name, space * 0.55, style);
        let w = self.c.text(&name, text_x, rect.y, style, strong);
        let how = match mark {
            Some(StepState::Failed(why)) => printable(why),
            Some(StepState::Waiting) => "was not done".to_string(),
            Some(StepState::Interrupted) => "was interrupted".to_string(),
            _ => how,
        };
        let color = if matches!(mark, Some(StepState::Failed(_))) {
            self.pal.red_text
        } else {
            quiet
        };
        let how = self.c.fit(&how, space - w - 14.0, style);
        self.c.text(&how, text_x + w + 14.0, rect.y, style, color);
        self.hit(back, action);
    }
}

fn state_text(batch: &Batch) -> Option<&'static str> {
    match batch.state() {
        State::Done => None,
        State::Partial => Some("not finished"),
        State::Failed => Some("nothing was changed"),
        State::Undone => Some("undone"),
        State::PartlyUndone => Some("partly undone"),
    }
}
