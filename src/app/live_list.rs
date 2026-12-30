//! The Live Streams window's list (Chatty-style): drawing the rows and platform sections,
//! the stream and list menus, `RowAction` and what it does, the removed-streams menu and
//! Chatty's "Info: channel" window. `watch_items` / `watch_urls` are shared with chat splits.

use super::*;

impl LiveApp {
    // ------------------------------------------------------------------ list

    pub(super) fn list_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Settings: compiled highlights / ignores / filters, always on top
        self.refresh_matchers();
        self.poll_plugins();
        self.apply_window_options(&ctx);
        // the Chatty-style list keeps its bold Arial look (the person's picture)
        let font = FontId::new(TEXT_SIZE, crate::style::list_family());
        let now = model::now_unix();
        let mut open: Option<(String, String)> = None;
        let mut action: Option<RowAction> = None;
        let mut shown = self.shown_streams();
        // one tab per platform that has someone live, with how many
        if self.settings.live_tabs && !self.show_removed && !shown.is_empty() {
            let live: Vec<(Platform, usize)> = Platform::ALL
                .iter()
                .map(|&p| {
                    (
                        p,
                        shown
                            .iter()
                            .filter(|&&i| self.streams[i].platform == p)
                            .count(),
                    )
                })
                .filter(|&(_, n)| n > 0)
                .collect();
            let tab = self
                .live_tab
                .filter(|t| live.iter().any(|(p, _)| p == t))
                .unwrap_or(live[0].0);
            // no bar for a single platform: one tab would only take a row
            if live.len() > 1 {
                ui.horizontal(|ui| {
                    for &(p, n) in &live {
                        let st = crate::style::TabState {
                            selected: p == tab,
                            ..Default::default()
                        };
                        let label = format!("{} ({n})", p.label());
                        if crate::style::tab_button(ui, &label, st, 0.0).0.clicked() {
                            self.live_tab = Some(p);
                        }
                    }
                });
            }
            shown.retain(|&i| self.streams[i].platform == tab);
        }

        // keyboard: up/down to select, Enter or Space to open chat, F5 to refresh
        let (up, down, enter, f5, delete) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::F5),
                i.key_pressed(egui::Key::Delete),
            )
        });
        let typing = ctx.egui_wants_keyboard_input();
        if f5 && !typing {
            action = Some(RowAction::Refresh);
        }
        if !self.show_removed && !shown.is_empty() && (up || down) && !typing {
            let cur = self
                .selected
                .as_ref()
                .and_then(|l| shown.iter().position(|&i| &self.streams[i].login == l));
            let next = match (cur, up) {
                (None, _) => 0,
                (Some(i), true) => i.saturating_sub(1),
                (Some(i), false) => (i + 1).min(shown.len() - 1),
            };
            self.selected = Some(self.streams[shown[next]].login.clone());
        }
        // Delete: leave the selected stream's chat (Enter joins it)
        if delete && !typing && !self.show_removed {
            if let Some(s) = self.selected.as_ref().and_then(|l| {
                shown
                    .iter()
                    .map(|&i| &self.streams[i])
                    .find(|s| &s.login == l)
            }) {
                action = Some(RowAction::Leave(if s.group.is_empty() {
                    s.login.clone()
                } else {
                    s.group.clone()
                }));
            }
        }
        if enter && !typing && !self.show_removed && self.multi.len() > 1 {
            // Enter with several picked streams opens them all
            action = Some(RowAction::OpenSelected);
        } else if enter && !typing && !self.show_removed {
            if let Some(s) = self.selected.as_ref().and_then(|l| {
                shown
                    .iter()
                    .map(|&i| &self.streams[i])
                    .find(|s| &s.login == l)
            }) {
                open = Some((s.group.clone(), s.display_name.clone()));
            }
        }

        let full = ui.available_rect_before_wrap();
        let bg_resp = ui.interact(full, ui.scope_id().with("list-bg"), Sense::click());
        let fav_ch = self.settings.fav_channels.clone();
        let fav_games = self.settings.fav_games.clone();
        let menu_state = MenuState {
            picked: self.multi.len(),
            sort: self.settings.sort,
            fav_first: self.settings.fav_first,
            favs_only: self.settings.favs_only,
        };

        if self.show_removed {
            self.removed_ui(ui, &font, now, &mut action);
        } else if shown.is_empty() {
            let msg = if !self.first_done || self.checking {
                format!("Checking {} channels...", self.list_len)
            } else if self.settings.favs_only && !self.streams.is_empty() {
                "None of your favourites is live. Right-click > Filter to show all.".to_string()
            } else if let Some(e) = &self.error {
                e.clone()
            } else {
                format!("None of your {} channels is live right now.", self.list_len)
            };
            ui.painter().text(
                full.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                font.clone(),
                TEXT,
            );
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    // section headings only when more than one platform is live
                    let several = self.settings.group_by_platform
                        && shown.iter().any(|&i| self.streams[i].platform != self.streams[shown[0]].platform);
                    let mut section: Option<Platform> = None;
                    for &i in &shown {
                        let s = &self.streams[i];
                        if several && section != Some(s.platform) {
                            section = Some(s.platform);
                            let count = shown.iter().filter(|&&j| self.streams[j].platform == s.platform).count();
                            paint_section(ui, s.platform, count);
                        }
                        let w = ui.available_width();
                        let body = body_galley(ui, s, &font, w - LEFT - RIGHT);
                        let h = row_height(&body);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                        // the id goes by the channel: an open menu or a click stays with it when
                        // a refresh moves the rows
                        let resp = ui.interact(rect, ui.scope_id().with(("stream", &s.login)), Sense::click());
                        if ui.is_rect_visible(rect) {
                            let mut icons = String::new();
                            if fav_ch.contains(&s.login) {
                                icons.push_str("★ ");
                            }
                            if !s.game.is_empty() && fav_games.contains(&s.game) {
                                icons.push_str("◆ ");
                            }
                            if self.is_chat_open(&s.login) {
                                icons.push_str("💬 ");
                            }
                            let platform_tag = if s.platform == Platform::Twitch { String::new() } else { format!("[{}] ", s.platform.label()) };
                            let header = format!("{icons}{platform_tag}{}", model::header_text(s, now));
                            let state = RowState {
                                selected: self.selected.as_deref() == Some(s.login.as_str()) || self.multi.contains(&s.login),
                                hovered: resp.hovered(),
                                new: now - s.status_changed < model::NEW_SECONDS,
                            };
                            paint_row(ui, rect, &header, body, &font, state);
                        }
                        if resp.clicked() {
                            let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
                            if shift {
                                // Shift+click: every stream from the selected one to this one
                                let from = self.selected.as_ref().and_then(|l| shown.iter().position(|&j| &self.streams[j].login == l));
                                let to = shown.iter().position(|&j| j == i).unwrap_or(0);
                                let (a, b) = match from {
                                    Some(f) => (f.min(to), f.max(to)),
                                    None => (to, to),
                                };
                                if !ctrl {
                                    self.multi.clear();
                                }
                                for &j in &shown[a..=b] {
                                    self.multi.insert(self.streams[j].login.clone());
                                }
                            } else if ctrl {
                                // Ctrl+click: add or remove this stream; the one selected before counts too
                                if self.multi.is_empty() {
                                    if let Some(prev) = self.selected.clone().filter(|p| *p != s.login) {
                                        self.multi.insert(prev);
                                    }
                                }
                                if !self.multi.remove(&s.login) {
                                    self.multi.insert(s.login.clone());
                                }
                                self.selected = Some(s.login.clone());
                            } else {
                                self.multi.clear();
                                self.selected = Some(s.login.clone());
                            }
                        }
                        if resp.double_clicked() {
                            if self.multi.len() > 1 && self.multi.contains(&s.login) {
                                // double-click on one of several picked streams opens them all
                                action = Some(RowAction::OpenSelected);
                            } else {
                                open = Some((s.group.clone(), s.display_name.clone()));
                            }
                        }
                        let resp = resp.on_hover_text(
                            "Double-click or Enter: open chat tab\nCtrl+click: pick several, Shift+click: pick a range; then Enter, double-click or right-click opens them all\nRight-click: Info, browser, player, Streamlink, sorting, favourites",
                        );
                        let target = Target {
                            group: s.group.clone(),
                            login: s.login.clone(),
                            name: s.display_name.clone(),
                            game: s.game.clone(),
                            fav: fav_ch.contains(&s.login),
                            game_fav: fav_games.contains(&s.game),
                            channels: self.row_channels(s),
                            chat_open: self.is_chat_open(if s.group.is_empty() { &s.login } else { &s.group }),
                        };
                        resp.context_menu(|ui| {
                            ui.set_min_width(220.0);
                            // with several streams picked, opening them all comes first
                            if menu_state.picked > 0 {
                                picked_items(ui, &mut action, menu_state.picked);
                                ui.separator();
                            }
                            stream_menu(ui, &mut action, &target);
                            ui.separator();
                            list_menu(ui, &mut action, &menu_state, Some(&target));
                        });
                    }
                });
        }

        if !self.show_removed {
            bg_resp.context_menu(|ui| {
                ui.set_min_width(220.0);
                list_menu(ui, &mut action, &menu_state, None);
            });
        }

        if let Some((login, name)) = open {
            self.selected = Some(login.clone());
            self.open_chat(&login, &name);
        }
        if let Some(a) = action {
            self.run_action(a);
        }

        // status: small text in the bottom-right corner while checking or after a message
        let status = if let Some((t, at)) = &self.note {
            (at.elapsed() < Duration::from_secs(6)).then(|| t.clone())
        } else {
            None
        }
        // a round takes about as long as the gap between rounds, so it's checking most of
        // the time: keep the time of the last finished check in view
        .or_else(|| {
            (self.checking && !self.streams.is_empty()).then(|| match self.updated_at {
                0 => "Updating...".to_string(),
                t => format!("Updated {} · updating...", crate::chat::clock_at(t)),
            })
        })
        .or_else(|| {
            (!self.streams.is_empty())
                .then(|| self.error.clone())
                .flatten()
        })
        // otherwise when the list was last brought up to date, so it's clear it's done
        .or_else(|| {
            (self.updated_at > 0)
                .then(|| format!("Updated {}", crate::chat::clock_at(self.updated_at)))
        });
        if let Some(t) = status {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                ui.scope_id().with("status"),
            ));
            let galley = painter.layout(
                t,
                FontId::proportional(12.0),
                TEXT,
                (full.width() - 60.0).max(100.0),
            );
            let pos = Pos2::new(
                full.right() - galley.size().x - 26.0,
                full.bottom() - galley.size().y - 10.0,
            );
            let r = Rect::from_min_size(pos, galley.size()).expand(6.0);
            painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(20, 20, 20, 235));
            painter.galley(pos, galley, TEXT);
        }
    }

    pub(super) fn run_action(&mut self, a: RowAction) {
        match a {
            RowAction::Chat(l, n) => {
                // a Kick/YouTube/TikTok row opens its Twitch channel's tab
                let g = self
                    .streams
                    .iter()
                    .chain(self.removed.iter().map(|(s, _)| s))
                    .find(|s| s.login == l)
                    .map(|s| s.group.clone())
                    .filter(|g| !g.is_empty())
                    .unwrap_or(l);
                self.open_chat(&g, &n)
            }
            RowAction::Leave(g) => self.leave_channel(&g),
            RowAction::Info(l) => self.info = Some(l),
            RowAction::Account => self.open_settings(Page::Accounts),
            RowAction::Browser(l) => {
                let (p, n) = tab_primary(&l);
                browser::open_url(&watch_urls(p, &n).0)
            }
            RowAction::OpenUrl(u) => browser::open_url(&u),
            // the user's own scheme from Settings (open_url only takes http/https)
            RowAction::OpenCustom(u) => browser::open_path(&u),
            RowAction::Copy(l) => self.ctx.copy_text(l),
            RowAction::Sort(m) => self.set_sort(m),
            RowAction::FavFirst(on) => {
                self.settings.fav_first = on;
                self.resort();
            }
            RowAction::FavsOnly(on) => self.settings.favs_only = on,
            RowAction::Fav(l, on) => {
                if on {
                    self.settings.fav_channels.insert(l);
                } else {
                    self.settings.fav_channels.remove(&l);
                }
                self.resort();
            }
            RowAction::FavGame(g, on) => {
                if g.is_empty() {
                    return;
                }
                if on {
                    self.settings.fav_games.insert(g);
                } else {
                    self.settings.fav_games.remove(&g);
                }
                self.resort();
            }
            RowAction::Removed(on) => self.show_removed = on,
            RowAction::Streamlink(l) => self.open_in_streamlink(&l),
            RowAction::StreamlinkOn(p, n, g) => self.streamlink_on(p, &n, &g),
            RowAction::OpenSelected => self.open_selected(false),
            RowAction::OpenSelectedSplits => self.open_selected(true),
            RowAction::OpenChannel => self.open_dialog = Some((Platform::Twitch, String::new())),
            RowAction::Settings => self.open_settings(Page::Accounts),
            RowAction::Platforms(g) => {
                let l = self.settings.links.get(&g).cloned().unwrap_or_default();
                self.links_edit = Some((g, l));
            }
            RowAction::Refresh => {
                if self.demo {
                    self.say("Sample data in screenshot mode");
                } else {
                    self.refresh();
                }
            }
            RowAction::Add => self.add_text = Some(String::new()),
            // bring the main (chat) window forward
            RowAction::Chats => self
                .ctx
                .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus),
        }
    }

    /// Chatty's "Offline/Left Streams" list: streams that went offline, newest first.
    fn removed_ui(
        &mut self,
        ui: &mut egui::Ui,
        font: &FontId,
        now: i64,
        action: &mut Option<RowAction>,
    ) {
        egui::Panel::bottom("removed-back")
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| {
                if ui.button("Back to Live Streams").clicked() {
                    *action = Some(RowAction::Removed(false));
                }
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.removed.is_empty() {
                let r = ui.available_rect_before_wrap();
                ui.painter().text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    "No stream went offline yet.",
                    font.clone(),
                    TEXT,
                );
                return;
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for (s, at) in &self.removed {
                        let w = ui.available_width();
                        let body = body_galley(ui, s, font, w - LEFT - RIGHT);
                        let h = row_height(&body);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                        // by stream, as in the live list (a channel can be here twice)
                        let id = ui.scope_id().with(("removed", &s.login, at));
                        let resp = ui.interact(rect, id, Sense::click());
                        let header = format!(
                            "{} (offline {} ago, was live {})",
                            s.display_name,
                            model::format_uptime(now - at),
                            model::format_uptime(at - s.started)
                        );
                        let state = RowState {
                            selected: false,
                            hovered: resp.hovered(),
                            new: false,
                        };
                        paint_row(ui, rect, &header, body, font, state);
                        if resp.double_clicked() {
                            *action =
                                Some(RowAction::Chat(s.login.clone(), s.display_name.clone()));
                        }
                        let target = Target {
                            group: s.group.clone(),
                            login: s.login.clone(),
                            name: s.display_name.clone(),
                            game: s.game.clone(),
                            fav: self.settings.fav_channels.contains(&s.login),
                            game_fav: self.settings.fav_games.contains(&s.game),
                            channels: self.row_channels(s),
                            chat_open: self.is_chat_open(if s.group.is_empty() {
                                &s.login
                            } else {
                                &s.group
                            }),
                        };
                        resp.context_menu(|ui| {
                            ui.set_min_width(220.0);
                            stream_menu(ui, action, &target);
                            ui.separator();
                            if ui.button("Back to Live Streams").clicked() {
                                *action = Some(RowAction::Removed(false));
                                ui.close();
                            }
                        });
                    }
                });
        });
    }

    /// Chatty's "Info: channel" window.
    pub(super) fn info_window(&mut self, ctx: &egui::Context) {
        let Some(login) = self.info.clone() else {
            return;
        };
        let s = self
            .streams
            .iter()
            .find(|s| s.login == login)
            .or_else(|| {
                self.removed
                    .iter()
                    .map(|(s, _)| s)
                    .find(|s| s.login == login)
            })
            .cloned();
        let live = self.streams.iter().any(|s| s.login == login);
        let mut open = true;
        let mut act: Option<RowAction> = None;
        egui::Window::new(format!("Info: {login}"))
            .id(egui::Id::unique("stream-info"))
            .open(&mut open)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .default_width(420.0)
            .show(ctx, |ui| {
                let Some(s) = &s else {
                    ui.label("This stream is no longer in the list.");
                    return;
                };
                let now = model::now_unix();
                egui::Grid::new("info-grid")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Channel");
                        ui.label(egui::RichText::new(&s.display_name).strong());
                        ui.end_row();
                        ui.label("Status");
                        ui.label(if live { "Live" } else { "Offline" });
                        ui.end_row();
                        ui.label("Title");
                        ui.add(egui::Label::new(&s.title).wrap());
                        ui.end_row();
                        ui.label("Game");
                        ui.label(if s.game.is_empty() {
                            "-"
                        } else {
                            s.game.as_str()
                        });
                        ui.end_row();
                        ui.label("Viewers");
                        ui.label(model::format_viewers(s.viewers));
                        ui.end_row();
                        ui.label("Uptime");
                        ui.label(format!(
                            "{} (since {})",
                            model::format_uptime(now - s.started),
                            chat::clock_at(s.started)
                        ));
                        ui.end_row();
                        ui.label("Last change");
                        ui.label(format!(
                            "{} ago",
                            model::format_uptime(now - s.status_changed)
                        ));
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Open chat tab").clicked() {
                        act = Some(RowAction::Chat(s.login.clone(), s.display_name.clone()));
                    }
                    if ui.button("Open stream in browser").clicked() {
                        act = Some(RowAction::Browser(s.login.clone()));
                    }
                });
            });
        if !open {
            self.info = None;
        }
        if let Some(a) = act {
            self.run_action(a);
        }
    }
}

pub(super) enum RowAction {
    Chat(String, String),
    /// Leave this chat (its group key).
    Leave(String),
    Info(String),
    Browser(String),
    OpenUrl(String),
    OpenCustom(String),
    /// Streamlink on one platform: (platform, channel there, group).
    StreamlinkOn(Platform, String, String),
    Copy(String),
    Sort(SortMode),
    FavFirst(bool),
    FavsOnly(bool),
    Fav(String, bool),
    FavGame(String, bool),
    Removed(bool),
    Platforms(String),
    Streamlink(String),
    OpenSelected,
    /// The picked streams as splits of one new tab.
    OpenSelectedSplits,
    OpenChannel,
    Settings,
    Refresh,
    Add,
    Chats,
    Account,
}

/// The stream a menu was opened on.
struct Target {
    login: String,
    /// The Twitch channel (chat tab) this stream belongs to.
    group: String,
    name: String,
    game: String,
    fav: bool,
    game_fav: bool,
    /// The streamer's channels: this row's platform first, then the others found for it.
    channels: Vec<(Platform, String)>,
    /// Its chat is open (offer "Leave chat").
    chat_open: bool,
}

/// A channel's page and pop-out player (Chatterino: "Open in browser", "Open player in browser").
pub fn watch_urls(p: Platform, name: &str) -> (String, Option<String>) {
    let n = name.trim();
    match p {
        Platform::Twitch => (
            format!("https://www.twitch.tv/{n}"),
            Some(format!(
                "https://player.twitch.tv/?channel={n}&parent=twitch.tv"
            )),
        ),
        Platform::Kick => (
            format!("https://kick.com/{n}"),
            Some(format!("https://player.kick.com/{n}")),
        ),
        Platform::YouTube => (format!("{}/live", platforms::youtube_url(n)), None),
        Platform::TikTok => (
            format!("https://www.tiktok.com/@{}/live", n.trim_start_matches('@')),
            None,
        ),
    }
}

/// The watch part of the channel menu, the same in the live list and in a chat split:
/// open in browser, open player in browser (per platform when there are several),
/// Streamlink, Platforms, copy name and address.
pub(super) fn watch_items(
    ui: &mut egui::Ui,
    action: &mut Option<RowAction>,
    channels: &[(Platform, String)],
    key: &str,
    group: &str,
) {
    use chat_main::{menu_atoms, menu_entry, menu_look};
    // an entry with its icon (the menus' look, see chat_main::menu_entry)
    let item = |ui: &mut egui::Ui,
                icon: &str,
                label: &str,
                action: &mut Option<RowAction>,
                a: &dyn Fn() -> RowAction| {
        if ui.add(menu_entry(icon, label, "")).clicked() {
            *action = Some(a());
            ui.close();
        }
    };
    if channels.len() <= 1 {
        if let Some((p, n)) = channels.first() {
            let (page, player) = watch_urls(*p, n);
            item(ui, "🌐", "Open in browser", action, &|| {
                RowAction::OpenUrl(page.clone())
            });
            if let Some(player) = player {
                item(ui, "▶", "Open player in browser", action, &|| {
                    RowAction::OpenUrl(player.clone())
                });
            }
        }
    } else {
        ui.menu_button(menu_atoms("🌐", "Open in browser"), |ui| {
            menu_look(ui);
            for (p, n) in channels {
                let (page, _) = watch_urls(*p, n);
                item(ui, "", &format!("{}  {n}", p.label()), action, &|| {
                    RowAction::OpenUrl(page.clone())
                });
            }
        });
        ui.menu_button(menu_atoms("▶", "Open player in browser"), |ui| {
            menu_look(ui);
            for (p, n) in channels {
                if let (_, Some(player)) = watch_urls(*p, n) {
                    item(ui, "", &format!("{}  {n}", p.label()), action, &|| {
                        RowAction::OpenUrl(player.clone())
                    });
                }
            }
        });
    }
    // Streamlink has plugins for Twitch, Kick, YouTube and TikTok: one entry per platform
    // the streamer has (greyed out when the installed Streamlink lacks the plugin)
    let sl_item = |ui: &mut egui::Ui,
                   action: &mut Option<RowAction>,
                   icon: &str,
                   label: &str,
                   p: Platform,
                   n: &str| {
        let ok = crate::streamlink::known_support(p) != Some(false);
        let r = ui.add_enabled(ok, menu_entry(icon, label, ""));
        let r = if ok {
            r
        } else {
            r.on_disabled_hover_text(format!(
                "The installed Streamlink has no {} plugin",
                p.label()
            ))
        };
        if r.clicked() {
            *action = Some(RowAction::StreamlinkOn(p, n.to_string(), group.to_string()));
            ui.close();
        }
    };
    if channels.len() <= 1 {
        match channels.first() {
            Some((p, n)) => sl_item(ui, action, "📺", "Open in Streamlink", *p, n),
            None => item(ui, "📺", "Open in Streamlink", action, &|| {
                RowAction::Streamlink(key.to_string())
            }),
        }
    } else {
        ui.menu_button(menu_atoms("📺", "Open in Streamlink"), |ui| {
            menu_look(ui);
            for (p, n) in channels {
                sl_item(ui, action, "", &format!("{}  {n}", p.label()), *p, n);
            }
        });
    }
    item(
        ui,
        "🔗",
        "Platforms.. (Twitch, Kick, YouTube, TikTok)",
        action,
        &|| RowAction::Platforms(group.to_string()),
    );
    ui.separator();
    if let Some((p, n)) = channels.first() {
        item(ui, "📋", "Copy channel name", action, &|| {
            RowAction::Copy(n.trim_start_matches('@').to_string())
        });
        let (page, _) = watch_urls(*p, n);
        item(ui, "📋", "Copy channel URL", action, &|| {
            RowAction::Copy(page.clone())
        });
    }
}

impl LiveApp {
    /// Every platform channel of a tab key / group: its own first, then the found ones.
    pub fn channels_of(&self, key: &str) -> Vec<(Platform, String)> {
        let (own, name) = tab_primary(key);
        let mut out = vec![(own, name)];
        if let Some(l) = self
            .settings
            .links
            .get(key)
            .or_else(|| self.settings.matched.get(key))
        {
            for p in Platform::ALL {
                let v = l.get(p).trim();
                if !v.is_empty() && !out.iter().any(|(q, _)| *q == p) {
                    out.push((p, v.to_string()));
                }
            }
        }
        out
    }

    /// A live-list row's channels: the row's platform first.
    fn row_channels(&self, s: &Stream) -> Vec<(Platform, String)> {
        let (p, n) = tab_primary(&s.login);
        let mut out = vec![(p, n)];
        let group = if s.group.is_empty() {
            &s.login
        } else {
            &s.group
        };
        for c in self.channels_of(group) {
            if !out.iter().any(|(q, _)| *q == c.0) {
                out.push(c);
            }
        }
        out
    }
}

struct MenuState {
    /// How many streams are picked with Ctrl+click.
    picked: usize,
    sort: SortMode,
    fav_first: bool,
    favs_only: bool,
}

fn item(
    ui: &mut egui::Ui,
    label: &str,
    action: &mut Option<RowAction>,
    a: impl FnOnce() -> RowAction,
) {
    if ui.button(label).clicked() {
        *action = Some(a());
        ui.close();
    }
}

/// The stream part of the menu (Chatty: "Info: name", then the stream options).
fn stream_menu(ui: &mut egui::Ui, action: &mut Option<RowAction>, t: &Target) {
    item(ui, &format!("Info: {}", t.login), action, || {
        RowAction::Info(t.login.clone())
    });
    ui.separator();
    item(ui, "Open chat tab   Enter", action, || {
        RowAction::Chat(t.login.clone(), t.name.clone())
    });
    if t.chat_open {
        item(ui, "Leave chat   Delete", action, || {
            RowAction::Leave(if t.group.is_empty() {
                t.login.clone()
            } else {
                t.group.clone()
            })
        });
    }
    watch_items(ui, action, &t.channels, &t.login, &t.group);
}

fn fav_items(ui: &mut egui::Ui, action: &mut Option<RowAction>, t: Option<&Target>) {
    let Some(t) = t else {
        ui.weak("Right-click a stream to favourite it");
        return;
    };
    if !t.fav {
        item(ui, "★ Favorite", action, || {
            RowAction::Fav(t.login.clone(), true)
        });
    } else {
        item(ui, "Unfavorite", action, || {
            RowAction::Fav(t.login.clone(), false)
        });
    }
    if !t.game.is_empty() {
        if !t.game_fav {
            item(ui, "◆ Favorite Game", action, || {
                RowAction::FavGame(t.game.clone(), true)
            });
        } else {
            item(ui, "Unfavorite Game", action, || {
                RowAction::FavGame(t.game.clone(), false)
            });
        }
    }
}

/// The list part of the menu, in Chatty's order: Sort by.., Filter, More Settings..,
/// Removed Streams.., Refresh.
/// Opening the streams picked with Ctrl/Shift+click: as tabs, or as splits of one tab.
fn picked_items(ui: &mut egui::Ui, action: &mut Option<RowAction>, n: usize) {
    item(
        ui,
        &format!("Open the {n} picked streams as tabs"),
        action,
        || RowAction::OpenSelected,
    );
    item(
        ui,
        &format!("Open the {n} picked streams as splits in one tab"),
        action,
        || RowAction::OpenSelectedSplits,
    );
}

fn list_menu(
    ui: &mut egui::Ui,
    action: &mut Option<RowAction>,
    st: &MenuState,
    t: Option<&Target>,
) {
    if st.picked > 0 {
        if t.is_none() {
            picked_items(ui, action, st.picked);
            ui.separator();
        }
    } else {
        ui.weak("Ctrl+click or Shift+click streams to pick several");
    }
    item(ui, "Open channel..", action, || RowAction::OpenChannel);
    ui.menu_button("Sort by..", |ui| {
        for m in SortMode::ALL {
            if ui
                .radio(st.sort == m, m.label())
                .on_hover_text(m.hint())
                .clicked()
            {
                *action = Some(RowAction::Sort(m));
                ui.close();
            }
        }
        ui.separator();
        let mut on = st.fav_first;
        if ui
            .checkbox(&mut on, "Favorites first")
            .on_hover_text("Favorite channels and favorite games are at the top")
            .clicked()
        {
            *action = Some(RowAction::FavFirst(on));
            ui.close();
        }
        ui.separator();
        fav_items(ui, action, t);
    });
    ui.menu_button("Filter", |ui| {
        let mut on = st.favs_only;
        if ui.checkbox(&mut on, "Show favorites only").clicked() {
            *action = Some(RowAction::FavsOnly(on));
            ui.close();
        }
        ui.separator();
        fav_items(ui, action, t);
    });
    ui.menu_button("More Settings..", |ui| {
        item(ui, "Add channel..", action, || RowAction::Add);
        item(ui, "Account (follows and sending)..", action, || {
            RowAction::Account
        });
    });
    item(ui, "Removed Streams..", action, || RowAction::Removed(true));
    ui.separator();
    item(ui, "Refresh  (F5)", action, || RowAction::Refresh);
    ui.separator();
    item(ui, "Show chat window", action, || RowAction::Chats);
    ui.weak("Alt+L shows / hides this window");
    item(ui, "Settings..", action, || RowAction::Settings);
}

/// Title and "(Game)" below the rule, wrapped to the width like Chatty's text area.
/// Lines are 15 px apart, as in the picture.
fn body_galley(ui: &egui::Ui, s: &Stream, font: &FontId, width: f32) -> Arc<egui::Galley> {
    let mut text = s.title.clone();
    if !s.game.is_empty() {
        text.push_str(&format!("\n({})", s.game));
    }
    let mut fmt = egui::TextFormat::simple(font.clone(), TEXT);
    fmt.line_height = Some(LINE_H);
    let mut job = egui::text::LayoutJob::single_section(text, fmt);
    job.wrap.max_width = width.max(40.0);
    ui.painter().layout_job(job)
}

/// One title line plus the game line gives the picture's 60 px; each wrapped
/// line adds 15 px.
fn row_height(body: &egui::Galley) -> f32 {
    let rows = body.rows.len().max(1) as f32;
    (TITLE_Y - LINE_H / 2.0) + rows * LINE_H + (ROW_H - TITLE_Y - LINE_H * 1.5)
}

fn single_line(ui: &egui::Ui, text: &str, font: &FontId, max_w: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat::simple(font.clone(), TEXT),
    );
    job.wrap.max_width = max_w.max(20.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

/// A platform section heading in the live list: "Kick (3)" on a darker band.
fn paint_section(ui: &mut egui::Ui, platform: Platform, count: usize) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, SECTION_H), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, SECTION_BG);
    p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, RULE));
    p.text(
        Pos2::new(rect.left() + LEFT, rect.center().y),
        egui::Align2::LEFT_CENTER,
        format!("{} ({count})", platform.label()),
        FontId::new(TEXT_SIZE + 1.5, crate::style::list_family()),
        platform.color(),
    );
}

#[derive(Clone, Copy)]
struct RowState {
    selected: bool,
    hovered: bool,
    /// Went live or changed title/game in the last 3 minutes.
    new: bool,
}

fn paint_row(
    ui: &egui::Ui,
    rect: Rect,
    header: &str,
    body: Arc<egui::Galley>,
    font: &FontId,
    st: RowState,
) {
    let p = ui.painter();
    if st.selected {
        p.rect_filled(rect, 0.0, SELECTED);
    } else if st.hovered {
        p.rect_filled(rect, 0.0, HOVER);
    }
    let left = rect.left() + LEFT;
    let right = rect.right() - RIGHT;
    let width = right - left;

    // rule with the name centred on it; Chatty draws it differently for new and selected streams
    let rule_y = rect.top() + RULE_Y + 0.5;
    let name = single_line(ui, header, font, width - 2.0 * NAME_GAP);
    let nx = rect.center().x - name.size().x / 2.0;
    let color = if st.new {
        RULE_NEW
    } else if st.selected {
        RULE_SELECTED
    } else {
        RULE
    };
    let stroke = Stroke::new(if st.new { 2.0 } else { 1.0 }, color);
    p.hline(left..=(nx - NAME_GAP), rule_y, stroke);
    p.hline((nx + name.size().x + NAME_GAP)..=right, rule_y, stroke);
    p.galley(Pos2::new(nx, rule_y - name.size().y / 2.0), name, TEXT);

    // +1 px: with 15 px lines the text sits 1 px high compared with the picture
    p.galley(
        Pos2::new(left, rect.top() + TITLE_Y - LINE_H / 2.0 + 1.0),
        body,
        TEXT,
    );
}
