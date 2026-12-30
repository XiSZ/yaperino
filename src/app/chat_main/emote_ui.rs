//! Emotes in the message box: chatterino7's emote window (with the Emojis tab), the
//! completion suggestions (emotes, chatters) and Moltorino's emote carousel.

use super::*;

impl LiveApp {
    /// The emote window, as chatterino7's emote popup: "Emotes in #channel", a search over
    /// all emotes, and the tabs Favourite, Subs, Channel, Global and Emojis, each set under a
    /// centred title. Click: add to the message; right-click: the emote's menu.
    pub(super) fn emote_menu_window(&mut self, ctx: &egui::Context, act: &mut MainActions) {
        if !self.emote_menu {
            return;
        }
        let mut open = true;
        let group = self
            .chats
            .get(self.active_chat)
            .map(|t| t.login.clone())
            .unwrap_or_default();
        let channel = self
            .chats
            .get(self.active_chat)
            .and_then(|t| t.twitch.clone())
            .unwrap_or_else(|| group.clone());
        let shown_channel = self
            .chats
            .get(self.active_chat)
            .map(|t| t.display.clone())
            .unwrap_or_default();
        let favourites: std::collections::HashSet<String> = self
            .settings
            .emote_favourites
            .iter()
            .map(|(n, _, _)| n.clone())
            .collect();
        // the sets of each tab: (title, emotes)
        let provider = |label: &str| match label {
            "FFZ" => emotes::Provider::Ffz,
            "BTTV" => emotes::Provider::Bttv,
            "7TV" => emotes::Provider::SevenTv,
            "Kick" => emotes::Provider::Kick,
            "YouTube" => emotes::Provider::YouTube,
            _ => emotes::Provider::Twitch,
        };
        let to_emotes = |list: &Vec<(String, String, String)>| -> Vec<emotes::Emote> {
            list.iter()
                .map(|(n, u, p)| emotes::Emote {
                    name: n.clone(),
                    url: u.clone(),
                    provider: provider(p),
                })
                .collect()
        };
        const TABS: [&str; 6] = ["Favourite", "Recent", "Subs", "Channel", "Global", "Emojis"];
        let kind_list = |k: &str| -> Vec<emotes::Emote> {
            self.emotes
                .user_twitch
                .iter()
                .filter(|(kk, _)| kk == k)
                .map(|(_, e)| e.clone())
                .collect()
        };
        // your own Twitch emotes: the global sets, or the others
        let kind_sets = |global: bool| -> Vec<(String, Vec<emotes::Emote>)> {
            let kinds: std::collections::BTreeSet<&String> =
                self.emotes.user_twitch.iter().map(|(k, _)| k).collect();
            kinds
                .into_iter()
                .filter(|k| k.to_lowercase().contains("global") == global)
                .map(|k| (k.clone(), kind_list(k)))
                .collect()
        };
        let sorted = |m: &emotes::EmoteMap| -> Vec<emotes::Emote> {
            let mut v: Vec<emotes::Emote> = m.values().cloned().collect();
            v.sort_by_cached_key(|e| e.name.to_lowercase());
            v
        };
        // a tab's sections of (heading, emotes), made only for the tabs being drawn: this
        // runs every frame, and a channel can have thousands of emotes
        let sets_of = |tab: &str| -> Vec<(String, Vec<emotes::Emote>)> {
            match tab {
                // Favourite holds only what you added; the emotes you used are under Recent
                "Favourite" => vec![(
                    "Favourite".into(),
                    to_emotes(&self.settings.emote_favourites),
                )],
                "Recent" => vec![("Recent".into(), to_emotes(&self.settings.recent_emotes))],
                "Subs" => kind_sets(false),
                "Channel" => {
                    let mut sets = Vec::new();
                    if let Some(set) = self.emotes.channels.get(&channel) {
                        sets.push(("FrankerFaceZ".into(), sorted(&set.ffz)));
                        sets.push(("BetterTTV".into(), sorted(&set.bttv)));
                        sets.push(("7TV".into(), sorted(&set.seventv)));
                    }
                    if let Some(kick) = self.emotes.kick_sets.get(&group) {
                        sets.extend(kick.iter().cloned());
                    }
                    sets
                }
                "Global" => {
                    let mut sets = kind_sets(true);
                    sets.push(("FrankerFaceZ".into(), sorted(&self.emotes.global.ffz)));
                    sets.push(("BetterTTV".into(), sorted(&self.emotes.global.bttv)));
                    sets.push(("7TV".into(), sorted(&self.emotes.global.seventv)));
                    sets
                }
                _ => Vec::new(),
            }
        };
        let title = if shown_channel.is_empty() {
            "Emotes".to_string()
        } else {
            format!("Emotes in #{shown_channel}")
        };
        egui::Window::new(title)
            .id(egui::Id::unique("emote-menu"))
            .open(&mut open)
            .collapsible(false)
            // opens centred, Chatterino's emote popup size; it can be moved and resized
            .default_rect(egui::Rect::from_center_size(
                ctx.content_rect().center(),
                Vec2::new(620.0, 500.0),
            ))
            .min_size([320.0, 260.0])
            .max_size([980.0, 840.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.emote_search).hint_text("Search all emotes...").desired_width(f32::INFINITY));
                let q = self.emote_search.trim().to_lowercase();
                if q.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (i, name) in TABS.iter().enumerate() {
                            if crate::style::flat_tab(ui, name, self.emote_tab == i, crate::style::theme::c().accent).clicked() {
                                self.emote_tab = i;
                            }
                        }
                    });
                    ui.separator();
                }
                let tab = TABS[self.emote_tab.min(TABS.len() - 1)];
                egui::ScrollArea::vertical().id_salt("emote-scroll").auto_shrink([false, false]).show(ui, |ui| {
                    // one set: a centred title, then its emotes centred and wrapped
                    let mut set_ui = |ui: &mut egui::Ui, title: &str, list: Vec<&emotes::Emote>| {
                        if list.is_empty() {
                            return;
                        }
                        ui.vertical_centered(|ui| ui.label(egui::RichText::new(title).strong().color(crate::style::theme::c().strong_text)));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                            for e in list {
                                let r = crate::style::emote_button(ui, e);
                                if r.clicked() {
                                    act.picked = Some(e.clone());
                                }
                                // right-click: add, favourite, copy name, copy / open link
                                r.context_menu(|ui| match crate::style::emote_menu_items(ui, e, favourites.contains(&e.name)) {
                                    Some(crate::style::LineAction::Add(_)) => act.picked = Some(e.clone()),
                                    Some(crate::style::LineAction::Favourite(f)) => act.favourite = Some(f),
                                    Some(_) | None => {}
                                });
                            }
                        });
                        ui.add_space(8.0);
                    };
                    if !q.is_empty() {
                        // the search goes through every tab, each emote once
                        let mut seen = std::collections::HashSet::new();
                        for tab in TABS {
                            for (title, list) in &sets_of(tab) {
                                let hits: Vec<&emotes::Emote> = list.iter().filter(|e| e.name.to_lowercase().contains(&q) && seen.insert(e.url.clone())).collect();
                                set_ui(ui, title, hits);
                            }
                        }
                        let emoji: Vec<&(&str, &str)> = EMOJIS.iter().filter(|(_, n)| n.contains(q.as_str())).collect();
                        if !emoji.is_empty() {
                            emoji_grid(ui, &emoji, act);
                        }
                    } else if tab == "Emojis" {
                        let all: Vec<&(&str, &str)> = EMOJIS.iter().collect();
                        emoji_grid(ui, &all, act);
                    } else {
                        let mut any = false;
                        for (title, list) in &sets_of(tab) {
                            any |= !list.is_empty();
                            set_ui(ui, title, list.iter().collect());
                        }
                        if !any {
                            ui.vertical_centered(|ui| {
                                ui.weak(match tab {
                                    "Favourite" => "Right-click an emote > Add to favourites.",
                                    "Recent" => "Emotes you use show up here.",
                                    "Subs" => "Sign in to Twitch to see your subscriber and follower emotes here.",
                                    "Channel" => "This channel has no 7TV, BTTV, FFZ or Kick emotes (or they are still loading).",
                                    _ => "Loading...",
                                })
                            });
                        }
                    }
                });
            });
        if !open {
            self.emote_menu = false;
        }
    }
}

/// Where the word being typed starts: after the last space of any kind. A wide (U+3000)
/// or non-breaking (U+00A0) space is more than one byte, so "+ 1" would cut into it.
pub(super) fn last_word_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// One completion suggestion.
pub(super) struct Completion {
    pub(super) label: String,
    /// What replaces the typed word.
    pub(super) insert: String,
    pub(super) note: String,
    pub(super) image: Option<String>,
    /// The suggestion starts with what was typed (Tab completion uses only these).
    pub(super) prefix: bool,
}

/// Which suggestions the emote carousel shows: all of them when they fit (7), else a window
/// of 7 with the chosen one in the middle, wrapping around the ends.
pub(super) fn carousel_window(n: usize, sel: usize) -> Vec<usize> {
    const SHOWN: usize = 7;
    if n <= SHOWN {
        return (0..n).collect();
    }
    let start = (sel + n - SHOWN / 2) % n;
    (0..SHOWN).map(|k| (start + k) % n).collect()
}

/// The emote carousel (Moltorino): suggestions as a row of pictures above the message box,
/// the chosen one bigger and highlighted, names underneath. Returns a clicked one's index.
pub(super) fn emote_carousel(
    ctx: &egui::Context,
    id: egui::Id,
    at: egui::Pos2,
    items: &[(String, Option<String>)],
    sel: usize,
    hint: &str,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let sel = sel.min(items.len() - 1);
    let theme = crate::style::theme::c();
    let mut clicked = None;
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for i in carousel_window(items.len(), sel) {
                        let (name, image) = &items[i];
                        let chosen = i == sel;
                        let (rect, r) =
                            ui.allocate_exact_size(Vec2::new(68.0, 66.0), Sense::click());
                        if chosen {
                            ui.painter()
                                .rect_filled(rect, 6.0, theme.accent.gamma_multiply(0.28));
                        } else if r.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                6.0,
                                ui.visuals().widgets.hovered.weak_bg_fill,
                            );
                        }
                        let picture = Rect::from_center_size(
                            rect.center() - Vec2::new(0.0, 7.0),
                            Vec2::new(60.0, if chosen { 42.0 } else { 30.0 }),
                        );
                        match image {
                            Some(url) => {
                                let img =
                                    crate::style::emote_image(ui.ctx(), url).tint(if chosen {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_white_alpha(150)
                                    });
                                // keep the emote's shape: as big as fits, wide ones stay wide
                                let size = img
                                    .load_for_size(ui.ctx(), picture.size())
                                    .ok()
                                    .and_then(|t| t.size())
                                    .filter(|s| s.x > 0.0 && s.y > 0.0)
                                    .unwrap_or(Vec2::splat(picture.height()));
                                let scale =
                                    (picture.width() / size.x).min(picture.height() / size.y);
                                img.paint_at(
                                    ui,
                                    Rect::from_center_size(picture.center(), size * scale),
                                );
                            }
                            None => {
                                ui.painter().text(
                                    picture.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "@",
                                    egui::FontId::proportional(if chosen { 24.0 } else { 18.0 }),
                                    theme.system,
                                );
                            }
                        }
                        let short: String = if name.chars().count() > 9 {
                            name.chars().take(8).chain(['…']).collect()
                        } else {
                            name.clone()
                        };
                        ui.painter().text(
                            rect.center_bottom() - Vec2::new(0.0, 4.0),
                            egui::Align2::CENTER_BOTTOM,
                            short,
                            egui::FontId::proportional(11.0),
                            if chosen {
                                theme.strong_text
                            } else {
                                theme.system
                            },
                        );
                        if r.on_hover_text(name.as_str()).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&items[sel].0)
                            .strong()
                            .color(theme.strong_text),
                    );
                    ui.weak(format!("{} / {}   {hint}", sel + 1, items.len()));
                });
            });
        });
    clicked
}

impl LiveApp {
    /// Emotes for completion: the account's Twitch emotes, the channel's 7TV / BTTV / FFZ
    /// and Kick emotes, then the global ones; names starting with the text first.
    pub(super) fn complete_emotes(&self, idx: usize, q: &str, max: usize) -> Vec<Completion> {
        let tab = &self.chats[idx];
        let channel = tab.twitch.clone().unwrap_or_else(|| tab.login.clone());
        let mut all: Vec<&emotes::Emote> = Vec::new();
        all.extend(self.emotes.user_twitch.iter().map(|(_, e)| e));
        if let Some(set) = self.emotes.channels.get(&channel) {
            all.extend(
                set.seventv
                    .values()
                    .chain(set.bttv.values())
                    .chain(set.ffz.values()),
            );
        }
        if let Some(sets) = self.emotes.kick_sets.get(&tab.login) {
            for (_, list) in sets {
                all.extend(list.iter());
            }
        }
        let g = &self.emotes.global;
        all.extend(
            g.seventv
                .values()
                .chain(g.bttv.values())
                .chain(g.ffz.values()),
        );
        let ql = q.to_lowercase();
        let mut seen = HashSet::new();
        let mut starts: Vec<Completion> = Vec::new();
        let mut contains: Vec<Completion> = Vec::new();
        for e in all {
            let nl = e.name.to_lowercase();
            if !seen.insert(e.name.clone()) {
                continue;
            }
            let c = |prefix| Completion {
                label: e.name.clone(),
                insert: e.name.clone(),
                note: e.provider.label().to_string(),
                image: Some(e.url.clone()),
                prefix,
            };
            if nl.starts_with(&ql) {
                starts.push(c(true));
            } else if nl.contains(&ql) {
                contains.push(c(false));
            }
        }
        starts.sort_by_key(|c| c.label.len());
        starts.extend(contains);
        starts.truncate(max);
        starts
    }

    /// Chatters for completion: who wrote in this chat, most recent first.
    pub(super) fn complete_users(
        &self,
        idx: usize,
        q: &str,
        max: usize,
        at: bool,
    ) -> Vec<Completion> {
        let ql = q.to_lowercase();
        let mut seen = HashSet::new();
        let mut starts = Vec::new();
        let mut contains = Vec::new();
        for line in self.chats[idx].lines.iter().rev() {
            if let ChatLine::Msg { name, platform, .. } = line {
                let nl = name.to_lowercase();
                if !seen.insert(nl.clone()) {
                    continue;
                }
                let c = |prefix| Completion {
                    label: name.clone(),
                    insert: if at { format!("@{name}") } else { name.clone() },
                    note: platform.label().to_string(),
                    image: None,
                    prefix,
                };
                if nl.starts_with(&ql) {
                    starts.push(c(true));
                } else if nl.contains(&ql) {
                    contains.push(c(false));
                }
            }
        }
        starts.extend(contains);
        starts.truncate(max);
        starts
    }
}

/// Emoji for the emote window's Emojis tab: (emoji, search words).
const EMOJIS: [(&str, &str); 96] = [
    ("😀", "grinning smile"),
    ("😂", "joy laugh tears"),
    ("🤣", "rofl laugh"),
    ("😊", "blush smile"),
    ("😍", "heart eyes love"),
    ("😘", "kiss"),
    ("😎", "cool sunglasses"),
    ("🤔", "thinking hmm"),
    ("😐", "neutral"),
    ("🙄", "eye roll"),
    ("😏", "smirk"),
    ("😮", "wow open mouth"),
    ("😴", "sleep"),
    ("😛", "tongue"),
    ("😉", "wink"),
    ("😢", "cry sad"),
    ("😭", "sob cry"),
    ("😡", "angry rage"),
    ("🤬", "swear"),
    ("😱", "scream fear"),
    ("😳", "flushed"),
    ("🥺", "pleading"),
    ("🤯", "mind blown"),
    ("🥳", "party"),
    ("😇", "angel innocent"),
    ("🤡", "clown"),
    ("💀", "skull dead"),
    ("👻", "ghost"),
    ("👽", "alien"),
    ("🤖", "robot"),
    ("😺", "cat smile"),
    ("🙈", "see no evil monkey"),
    ("🙉", "hear no evil"),
    ("🙊", "speak no evil"),
    ("💩", "poop"),
    ("👍", "thumbs up yes"),
    ("👎", "thumbs down no"),
    ("👏", "clap"),
    ("🙌", "raise hands"),
    ("🙏", "pray please thanks"),
    ("👋", "wave hi bye"),
    ("🤝", "handshake"),
    ("✌", "peace victory"),
    ("🤞", "fingers crossed luck"),
    ("👌", "ok"),
    ("👀", "eyes look"),
    ("💪", "strong muscle"),
    ("🫡", "salute"),
    ("🤷", "shrug"),
    ("🤦", "facepalm"),
    ("❤", "heart red love"),
    ("🧡", "orange heart"),
    ("💛", "yellow heart"),
    ("💚", "green heart"),
    ("💙", "blue heart"),
    ("💜", "purple heart"),
    ("🖤", "black heart"),
    ("🤍", "white heart"),
    ("💔", "broken heart"),
    ("💯", "hundred"),
    ("🔥", "fire lit"),
    ("✨", "sparkles"),
    ("⭐", "star"),
    ("🌟", "glowing star"),
    ("⚡", "lightning zap"),
    ("💥", "boom"),
    ("🎉", "tada party"),
    ("🎊", "confetti"),
    ("🎁", "gift present"),
    ("🏆", "trophy win"),
    ("🎮", "game controller"),
    ("🕹", "joystick"),
    ("🎵", "music note"),
    ("🎶", "notes music"),
    ("🎤", "mic sing"),
    ("📺", "tv"),
    ("📢", "loudspeaker"),
    ("🔔", "bell"),
    ("💰", "money bag"),
    ("💎", "gem diamond"),
    ("🍕", "pizza"),
    ("🍔", "burger"),
    ("🍟", "fries"),
    ("🍿", "popcorn"),
    ("☕", "coffee"),
    ("🍺", "beer"),
    ("🍷", "wine"),
    ("🎂", "cake birthday"),
    ("🍪", "cookie"),
    ("🍓", "strawberry"),
    ("🐶", "dog"),
    ("🐱", "cat"),
    ("🐸", "frog"),
    ("🐍", "snake"),
    ("🦀", "crab"),
    ("✅", "check yes"),
];

/// The Emojis tab: big emoji, click to add.
fn emoji_grid(ui: &mut egui::Ui, list: &[&(&str, &str)], act: &mut MainActions) {
    ui.vertical_centered(|ui| ui.label(egui::RichText::new("Emojis").strong()));
    ui.with_layout(
        // Top, not centre: a centred wrapping row takes the whole height left, so the
        // rows drift far apart.
        egui::Layout::left_to_right(egui::Align::Min)
            .with_main_wrap(true)
            .with_main_align(egui::Align::Center),
        |ui| {
            for (e, words) in list {
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new(*e).size(22.0))
                            .frame(false)
                            .min_size(Vec2::new(32.0, 32.0)),
                    )
                    .on_hover_text(*words)
                    .clicked()
                {
                    act.emoji = Some(e.to_string());
                }
            }
        },
    );
}
