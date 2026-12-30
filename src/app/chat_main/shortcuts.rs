//! Keyboard shortcuts of the chat window and of pop-out windows (Chatterino's defaults or the
//! person's own from Settings > Hotkeys, see hotkeys.rs).

use super::*;

impl LiveApp {
    // ------------------------------------------------------------- shortcuts

    pub(in crate::app) fn main_hotkeys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        // Settings > Hotkeys: the person's keys, else Chatterino's defaults (hotkeys.rs);
        // nothing while a new key is being recorded there
        if self.settings_ui.recording.is_some() {
            return;
        }
        let o = self.settings.hotkeys.clone();
        let k = |id: &str| crate::hotkeys::pressed(ctx, id, &o);
        // actions with more modifiers first, so Ctrl+Shift+T isn't taken as Ctrl+T
        let new_tab = k("new_tab");
        let close_tab = k("close_tab");
        let popup_tab = k("popup_tab");
        let prev_tab = k("prev_tab");
        let alt_l = k("live_window");
        let new_split = k("new_split");
        let close_split = k("close_split");
        let join = k("join_channel");
        let leave = k("leave_channel");
        let popup_split = k("popup_split");
        let next_tab = k("next_tab");
        let settings = k("settings");
        let change = k("change_channel");
        let reopen = k("reopen_split");
        // before Ctrl+F, so Ctrl+Shift+F isn't taken as Ctrl+F
        let search_all = k("search_all");
        let search = k("search");
        let toggle_tabs = k("toggle_tabs");
        let emotes = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E));
        let focus_left = k("focus_left");
        let focus_right = k("focus_right");
        let mut number: Option<usize> = None;
        for (i, id) in [
            "tab_1", "tab_2", "tab_3", "tab_4", "tab_5", "tab_6", "tab_7", "tab_8", "last_tab",
        ]
        .iter()
        .enumerate()
        {
            if k(id) {
                number = Some(i);
            }
        }
        if toggle_tabs {
            self.settings.tabs_hidden = !self.settings.tabs_hidden;
        }
        if alt_l {
            self.live_open = !self.live_open;
        }
        if new_tab {
            // Chatterino: Ctrl+Shift+T opens a new, empty tab
            self.new_empty_tab();
        } else if new_split {
            self.open_split_next = true;
            self.split_target = None;
            self.open_dialog = Some((Platform::Twitch, String::new()));
        }
        if join {
            // Chatty / Chatterino: join a channel in a new tab
            self.open_split_next = false;
            self.open_dialog = Some((Platform::Twitch, String::new()));
        }
        if leave {
            if let Some((_, key)) = self.focused_host() {
                self.leave_channel(&key);
            }
        }
        if close_tab && !self.pages.is_empty() {
            self.close_page(self.active_page);
        } else if close_split {
            if let Some((host, key)) = self.focused_host() {
                self.close_split(host, &key);
            }
        }
        if popup_tab {
            self.popup_page(self.active_page);
        } else if popup_split {
            if let Some((_, key)) = self.focused_host() {
                self.popup_split(&key);
            }
        }
        if !self.pages.is_empty() {
            let n = self.pages.len();
            if next_tab {
                self.select_page((self.active_page + 1) % n);
            }
            if prev_tab {
                self.select_page((self.active_page + n - 1) % n);
            }
            if let Some(i) = number {
                // Ctrl+9 is the last tab
                self.select_page(if i == 8 { n - 1 } else { i.min(n - 1) });
            }
        }
        if settings {
            self.open_settings(Page::General);
        }
        if change {
            if let Some((_, key)) = self.focused_host() {
                self.change_channel = Some(key);
                self.open_dialog = Some((Platform::Twitch, String::new()));
            }
        }
        if reopen {
            if let Some((key, name)) = self.closed_splits.pop() {
                self.open_split_next = true;
                self.open_chat(&key, &name);
            }
        }
        if search {
            // not the active chat itself: on an empty tab that one is in a hidden tab
            let shown = self.focused_host().is_some();
            if let Some(t) = self.chats.get_mut(self.active_chat).filter(|_| shown) {
                t.search = if t.search.is_some() {
                    None
                } else {
                    Some(String::new())
                };
            }
        }
        if emotes {
            self.emote_menu = !self.emote_menu;
        }
        if search_all {
            self.global_search = match self.global_search.take() {
                Some(_) => None,
                None => Some(super::search::GlobalSearch::default()),
            };
        }
        if focus_left || focus_right {
            if let Some((Host::Main(p), key)) = self.focused_host() {
                let splits = self.pages[p].splits.clone();
                if let Some(pos) = splits.iter().position(|k| *k == key) {
                    let next = if focus_left {
                        pos.saturating_sub(1)
                    } else {
                        (pos + 1).min(splits.len() - 1)
                    };
                    let k = splits[next].clone();
                    self.focus_key(&k);
                }
            }
        }
    }

    /// The split hotkeys inside a pop-out window (Chatterino popups have them too): new split
    /// (Ctrl+T, added to this window), close split (Ctrl+W), change channel, search, reopen,
    /// settings and the live list.
    pub(super) fn popup_hotkeys(&mut self, ctx: &egui::Context, id: u64) {
        if self.settings_ui.recording.is_some() {
            return;
        }
        let o = self.settings.hotkeys.clone();
        let k = |a: &str| crate::hotkeys::pressed(ctx, a, &o);
        let (new_split, close_split, change, search, reopen, settings, live) = (
            k("new_split"),
            k("close_split"),
            k("change_channel"),
            k("search"),
            k("reopen_split"),
            k("settings"),
            k("live_window"),
        );
        let (join, leave) = (k("join_channel"), k("leave_channel"));
        if join {
            self.open_split_next = false;
            self.open_dialog = Some((Platform::Twitch, String::new()));
        }
        // the split shown focused in this window (else its first)
        let key = self
            .popups
            .iter()
            .find(|(i, _)| *i == id)
            .and_then(|(_, pg)| {
                let focused = self
                    .chats
                    .get(self.active_chat)
                    .map(|t| t.login.clone())
                    .filter(|k| pg.splits.contains(k));
                focused.or_else(|| pg.splits.first().cloned())
            });
        if new_split {
            self.open_split_next = true;
            self.split_target = Some(id);
            self.open_dialog = Some((Platform::Twitch, String::new()));
        }
        if reopen {
            if let Some((k, name)) = self.closed_splits.pop() {
                self.open_split_next = true;
                self.split_target = Some(id);
                self.open_chat(&k, &name);
            }
        }
        if let Some(key) = key {
            if close_split {
                self.close_split(Host::Popup(id), &key);
            } else if leave {
                self.leave_channel(&key);
            }
            if change {
                self.change_channel = Some(key.clone());
                self.open_dialog = Some((Platform::Twitch, String::new()));
            }
            if search {
                if let Some(t) = self.chats.iter_mut().find(|t| t.login == key) {
                    t.search = if t.search.is_some() {
                        None
                    } else {
                        Some(String::new())
                    };
                }
            }
        }
        if settings {
            self.open_settings(Page::General);
        }
        if live {
            self.live_open = !self.live_open;
        }
    }
}
