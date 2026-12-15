//! Composer Slash-Argument `Tab` Completion & Vim Normal-Mode Counts/Operators.
//!
//! Parity with Codex CLI `0.172.0` / `0.177.0`:
//! - `Tab` completes slash-command arguments (`/tier ultrafast`, `/mode balanced`, `/review ai`, `/mcp`, etc.)
//! - Vim Normal Mode supports numeric count prefixes (`3w`, `2b`, `4l`, `2dd`), line/char edits
//!   (`dd`, `x`, `X`, `S`, `0`, `$`, `p`, `P`), and `u` / `Ctrl+R` undo-redo stacks.

use super::*;

const SLASH_ARG_SPECS: &[(&str, &[&str])] = &[
    ("tier", &["ultrafast", "fast", "flex", "auto"]),
    ("fast", &["ultrafast", "on", "flex", "off"]),
    ("mode", &["strict", "balanced", "yolo"]),
    ("fork", &["worktree"]),
    ("review", &["ai", "security"]),
    ("mcp", &["list", "reload", "login"]),
    ("diff", &["last"]),
    ("plan", &["on", "off"]),
    ("vim", &["on", "off"]),
    ("worktree", &["apply", "clean", "handoff"]),
    ("wt", &["apply", "clean", "handoff"]),
    ("goal", &["resume", "clear"]),
    ("import", &["all", "codex", "claude", "cursor"]),
    (
        "settings",
        &["general", "appearance", "providers", "shortcuts", "mcp"],
    ),
    (
        "personality",
        &["pragmatic", "friendly", "concise", "detailed", "none"],
    ),
    ("export", &["md", "json"]),
];

/// Computes the completed composer string when pressing `Tab` on a slash command or argument
/// (e.g. `/ti` -> `/tier `, `/tier ul` -> `/tier ultrafast`, `/tier ` -> `/tier ultrafast`).
pub(crate) fn complete_slash_command_or_arg(input: &str) -> Option<String> {
    if input.contains('\n') {
        return None;
    }
    let trimmed_start = input.trim_start();
    if !trimmed_start.starts_with('/') {
        return None;
    }
    let body = &trimmed_start[1..];
    if let Some(ws_idx) = body.find(char::is_whitespace) {
        let cmd = body[..ws_idx].to_ascii_lowercase();
        let arg_prefix = body[ws_idx..].trim();
        let candidates = SLASH_ARG_SPECS
            .iter()
            .find(|(c, _)| *c == cmd)
            .map(|(_, args)| *args)?;
        if arg_prefix.is_empty() {
            return candidates.first().map(|first| format!("/{cmd} {first}"));
        }
        // If exact match already, cycle to next candidate!
        if let Some(pos) = candidates
            .iter()
            .position(|cand| cand.eq_ignore_ascii_case(arg_prefix))
        {
            let next = candidates[(pos + 1) % candidates.len()];
            return Some(format!("/{cmd} {next}"));
        }
        let arg_lc = arg_prefix.to_ascii_lowercase();
        let matched = candidates.iter().find(|cand| cand.starts_with(&arg_lc))?;
        Some(format!("/{cmd} {matched}"))
    } else {
        // Command name completion if unambiguous or top match
        let q = body.to_ascii_lowercase();
        if q.is_empty() {
            return None;
        }
        if SLASH_ARG_SPECS.iter().any(|(c, _)| *c == q) {
            return SLASH_ARG_SPECS
                .iter()
                .find(|(c, _)| *c == q)
                .and_then(|(_, args)| args.first())
                .map(|first| format!("/{q} {first}"));
        }
        let matches = slash_commands::filter_slash_commands(&q);
        let best = matches.first()?;
        if best.name == q {
            None
        } else {
            let has_args = SLASH_ARG_SPECS.iter().any(|(c, _)| *c == best.name);
            Some(if has_args {
                format!("/{} ", best.name)
            } else {
                format!("/{}", best.name)
            })
        }
    }
}

/// Pure function applying count-aware Vim Normal-Mode editing commands to `(text, yank_reg)`:
/// returns `Some((new_text, new_yank_opt, enter_insert_mode))` when text/mode changed.
pub(crate) fn apply_vim_edit_op(
    text: &str,
    op: &str,
    count: usize,
    yank_buf: &str,
) -> Option<(String, Option<String>, bool)> {
    let n = count.clamp(1, 99);
    match op {
        "dd" => {
            if text.is_empty() {
                return Some((String::new(), Some(String::new()), false));
            }
            let lines: Vec<&str> = text.split('\n').collect();
            let take_n = n.min(lines.len());
            let removed = lines[..take_n].join("\n");
            let remaining = lines[take_n..].join("\n");
            Some((remaining, Some(removed), false))
        }
        "S" | "cc" => Some((String::new(), Some(text.to_string()), true)),
        "x" => {
            let mut chars: Vec<char> = text.chars().collect();
            if chars.is_empty() {
                return None;
            }
            let drop_n = n.min(chars.len());
            let start = chars.len() - drop_n;
            let yanked: String = chars.drain(start..).collect();
            Some((chars.into_iter().collect(), Some(yanked), false))
        }
        "X" => {
            let mut chars: Vec<char> = text.chars().collect();
            if chars.len() < 2 {
                return None;
            }
            let max_before_last = chars.len() - 1;
            let drop_n = n.min(max_before_last);
            let start = max_before_last - drop_n;
            let yanked: String = chars.drain(start..max_before_last).collect();
            Some((chars.into_iter().collect(), Some(yanked), false))
        }
        "p" => {
            if yank_buf.is_empty() {
                return None;
            }
            let repeated = std::iter::repeat_n(yank_buf, n)
                .collect::<Vec<_>>()
                .join("");
            let next = if text.is_empty() {
                repeated
            } else if yank_buf.contains('\n') || text.ends_with('\n') {
                format!("{text}\n{repeated}")
            } else {
                format!("{text}{repeated}")
            };
            Some((next, None, false))
        }
        "P" => {
            if yank_buf.is_empty() {
                return None;
            }
            let repeated = std::iter::repeat_n(yank_buf, n)
                .collect::<Vec<_>>()
                .join("");
            let next = if text.is_empty() {
                repeated
            } else if yank_buf.contains('\n') {
                format!("{repeated}\n{text}")
            } else {
                format!("{repeated}{text}")
            };
            Some((next, None, false))
        }
        _ => None,
    }
}

impl PiDesktopApp {
    pub(super) fn try_complete_slash_on_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let current = self.input_state.read(cx).value().to_string();
        let Some(completed) = complete_slash_command_or_arg(&current) else {
            return false;
        };
        if completed == current {
            return false;
        }
        self.push_composer_undo_snapshot(&current);
        self.input_state.update(cx, |inp, cx| {
            inp.set_value(completed.clone(), window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), completed);
        cx.notify();
        true
    }

    pub(crate) fn push_composer_undo_snapshot(&mut self, prev: &str) {
        if self
            .aux_ui
            .composer_undo_stack
            .last()
            .is_none_or(|last| last != prev)
        {
            self.aux_ui.composer_undo_stack.push(prev.to_string());
            if self.aux_ui.composer_undo_stack.len() > 64 {
                self.aux_ui.composer_undo_stack.remove(0);
            }
        }
        self.aux_ui.composer_redo_stack.clear();
    }

    pub(super) fn handle_vim_composer_key_down(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preferences.vim_composer_mode {
            return false;
        }
        let key = ev.keystroke.key.as_str();
        let modifiers = &ev.keystroke.modifiers;

        if key == "escape" {
            self.aux_ui.vim_normal_mode = true;
            self.aux_ui.vim_pending_count = None;
            self.aux_ui.vim_pending_d = false;
            cx.notify();
            return true;
        }
        if !self.aux_ui.vim_normal_mode {
            return false;
        }

        // Ctrl+R Redo in Normal Mode
        if modifiers.control && key.eq_ignore_ascii_case("r") {
            if let Some(redo_val) = self.aux_ui.composer_redo_stack.pop() {
                let cur = self.input_state.read(cx).value().to_string();
                self.aux_ui.composer_undo_stack.push(cur);
                self.aux_ui.restoring_composer_undo = true;
                self.input_state
                    .update(cx, |i, cx| i.set_value(redo_val.clone(), window, cx));
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), redo_val);
                self.aux_ui.restoring_composer_undo = false;
                cx.notify();
            }
            return true;
        }

        if modifiers.control || modifiers.platform || modifiers.alt {
            return false;
        }

        let key_ch = ev.keystroke.key_char.as_deref().unwrap_or(key);

        // Numeric count prefix `1..9` (or `0` when count already started)
        if key_ch.len() == 1 {
            let ch = key_ch.chars().next().unwrap_or(' ');
            if ch.is_ascii_digit() && (ch != '0' || self.aux_ui.vim_pending_count.is_some()) {
                let digit = (ch as usize) - ('0' as usize);
                let next = self
                    .aux_ui
                    .vim_pending_count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit)
                    .min(99);
                self.aux_ui.vim_pending_count = Some(next);
                cx.notify();
                return true;
            }
        }

        let count = self.aux_ui.vim_pending_count.take().unwrap_or(1);

        if self.aux_ui.vim_pending_d {
            self.aux_ui.vim_pending_d = false;
            if key_ch == "d" {
                return self.exec_vim_buffer_op("dd", count, window, cx);
            }
            return true;
        }

        match key_ch {
            "i" | "a" | "I" | "A" => {
                self.aux_ui.vim_normal_mode = false;
                cx.notify();
                true
            }
            "o" => {
                let cur = self.input_state.read(cx).value().to_string();
                self.push_composer_undo_snapshot(&cur);
                let next = format!("{cur}\n");
                self.input_state
                    .update(cx, |i, cx| i.set_value(next.clone(), window, cx));
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), next);
                self.aux_ui.vim_normal_mode = false;
                cx.notify();
                true
            }
            "O" => {
                let cur = self.input_state.read(cx).value().to_string();
                self.push_composer_undo_snapshot(&cur);
                let next = format!("\n{cur}");
                self.input_state
                    .update(cx, |i, cx| i.set_value(next.clone(), window, cx));
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), next);
                self.aux_ui.vim_normal_mode = false;
                cx.notify();
                true
            }
            "d" => {
                self.aux_ui.vim_pending_d = true;
                self.aux_ui.vim_pending_count = Some(count);
                cx.notify();
                true
            }
            "S" => self.exec_vim_buffer_op("S", count, window, cx),
            "x" => self.exec_vim_buffer_op("x", count, window, cx),
            "X" => self.exec_vim_buffer_op("X", count, window, cx),
            "p" => self.exec_vim_buffer_op("p", count, window, cx),
            "P" => self.exec_vim_buffer_op("P", count, window, cx),
            "u" => {
                let cur = self.input_state.read(cx).value().to_string();
                if self.undo_composer_draft(window, cx) {
                    self.aux_ui.composer_redo_stack.push(cur);
                }
                true
            }
            "h" | "l" | "w" | "b" | "0" | "$" => {
                let dir_key = match key_ch {
                    "h" => ("left", gpui::Modifiers::default(), count),
                    "l" => ("right", gpui::Modifiers::default(), count),
                    "w" => (
                        "right",
                        gpui::Modifiers {
                            alt: true,
                            ..Default::default()
                        },
                        count,
                    ),
                    "b" => (
                        "left",
                        gpui::Modifiers {
                            alt: true,
                            ..Default::default()
                        },
                        count,
                    ),
                    "0" => (
                        "left",
                        gpui::Modifiers {
                            platform: true,
                            ..Default::default()
                        },
                        1,
                    ),
                    _ => (
                        "right",
                        gpui::Modifiers {
                            platform: true,
                            ..Default::default()
                        },
                        1,
                    ),
                };
                for _ in 0..dir_key.2 {
                    window.dispatch_keystroke(
                        gpui::Keystroke {
                            modifiers: dir_key.1,
                            key: dir_key.0.to_string(),
                            key_char: None,
                        },
                        cx,
                    );
                }
                true
            }
            _ => false,
        }
    }

    fn exec_vim_buffer_op(
        &mut self,
        op: &str,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cur = self.input_state.read(cx).value().to_string();
        let yank = self
            .draft_state
            .drafts
            .get("__vim_yank__")
            .cloned()
            .unwrap_or_default();
        let Some((next, new_yank, enter_insert)) = apply_vim_edit_op(&cur, op, count, &yank) else {
            return true;
        };
        self.push_composer_undo_snapshot(&cur);
        if let Some(y) = new_yank {
            self.draft_state.drafts.insert("__vim_yank__".into(), y);
        }
        self.input_state
            .update(cx, |i, cx| i.set_value(next.clone(), window, cx));
        if next.is_empty() {
            self.draft_state.drafts.remove(&self.session.id);
        } else {
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), next);
        }
        if enter_insert {
            self.aux_ui.vim_normal_mode = false;
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_vim_edit_op, complete_slash_command_or_arg};

    #[core::prelude::v1::test]
    fn slash_tab_completes_command_and_cycles_arguments() {
        assert_eq!(
            complete_slash_command_or_arg("/tier ul").as_deref(),
            Some("/tier ultrafast")
        );
        assert_eq!(
            complete_slash_command_or_arg("/tier ultrafast").as_deref(),
            Some("/tier fast")
        );
        assert_eq!(
            complete_slash_command_or_arg("/mode y").as_deref(),
            Some("/mode yolo")
        );
        assert_eq!(
            complete_slash_command_or_arg("/rev").as_deref(),
            Some("/review ")
        );
    }

    #[core::prelude::v1::test]
    fn vim_counted_dd_x_s_and_p_transform_cleanly() {
        let (rem, yanked, ins) = apply_vim_edit_op("line1\nline2\nline3", "dd", 2, "").unwrap();
        assert_eq!(rem, "line3");
        assert_eq!(yanked.as_deref(), Some("line1\nline2"));
        assert!(!ins);

        let (pasted_before, _, _) = apply_vim_edit_op(&rem, "P", 1, "line1\nline2").unwrap();
        assert_eq!(pasted_before, "line1\nline2\nline3");

        let (x_before, _, _) = apply_vim_edit_op("abcd", "X", 2, "").unwrap();
        assert_eq!(x_before, "ad");

        let (cleared, y_s, enter_ins) = apply_vim_edit_op("draft", "S", 1, "").unwrap();
        assert!(cleared.is_empty());
        assert_eq!(y_s.as_deref(), Some("draft"));
        assert!(enter_ins);
    }
}
