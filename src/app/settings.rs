//! Everything saved: `Settings` with its defaults, and the saved types only it holds
//! (tab pages, pop-outs, highlight / ignore rules, filters, custom commands).

use super::*;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub sort: SortMode,
    /// Channels added in this window.
    pub extra: Vec<String>,
    /// Which Twitch account to use for follows and sending messages.
    pub account: AccountMode,
    /// Older single sign-in (moved into `twitch_accounts` on start).
    pub device: SavedDevice,
    /// This app's own Twitch accounts (Chatterino/Moltorino-style account list) and the current one.
    pub twitch_accounts: Vec<SavedDevice>,
    pub current_twitch: String,
    /// The Client ID of the person's Twitch app, for device login.
    pub twitch_client_id: String,
    /// Favourite channels (logins) and games, as in Chatty.
    pub fav_channels: HashSet<String>,
    pub fav_games: HashSet<String>,
    /// Chatty's "Favorites first" sort option and "Show favorites only" filter.
    pub fav_first: bool,
    pub favs_only: bool,
    /// Each Twitch channel's Kick / YouTube / TikTok channels.
    pub links: HashMap<String, Links>,
    /// Use the Kick account Moltorino is signed in with, for sending to Kick.
    pub use_moltorino_kick: bool,
    /// Ask GitHub for new versions and offer them (Settings > About).
    pub check_updates: bool,
    /// Seconds between live checks.
    pub refresh_secs: u64,
    pub chat_font: f32,
    pub timestamps: bool,
    /// Reopen chat tabs at start, and the tabs that were open: (tab key, name).
    pub restore_tabs: bool,
    pub open_tabs: Vec<(String, String)>,
    pub streamlink: crate::streamlink::StreamlinkSettings,
    /// This app's own YouTube (Google) sign-in.
    #[serde(with = "crate::secret::youtube")]
    pub youtube: crate::youtube_auth::YouTubeSaved,
    /// This app's own Kick sign-in (the person's Kick app).
    #[serde(with = "crate::secret::kick")]
    pub kick: crate::kick_auth::KickSaved,
    /// Emotes (Settings > Emotes), like Chatterino's emote settings.
    pub emote_scale: f32,
    pub show_emote_images: bool,
    pub emote_tooltips: bool,
    /// Animated emotes move; only while one of Yaperino's windows is focused.
    pub animate_emotes: bool,
    pub animate_only_focused: bool,
    pub show_badges: bool,
    /// FFZ, BTTV, 7TV switched off.
    pub emotes_off: [bool; 3],
    /// Recently used emotes for the emote menu: (name, url, provider label).
    pub recent_emotes: Vec<(String, String, String)>,
    pub recent_limit: usize,
    pub close_menu_on_pick: bool,
    /// Chat look (Settings > Chat).
    pub alternate_bg: bool,
    pub separators: bool,
    pub highlight_mentions: bool,
    /// One section per platform in the live list.
    pub group_by_platform: bool,
    /// The live list in tabs, one per platform, instead of one list.
    pub live_tabs: bool,
    /// Split header (Chatterino's header settings): viewers, uptime, title, game.
    pub header_viewers: bool,
    pub header_uptime: bool,
    pub header_title: bool,
    pub header_game: bool,
    /// Tabs with their splits: [(key, name)] per tab.
    pub open_pages: Vec<Vec<(String, String)>>,
    /// Open the Live Streams window when the app starts.
    pub live_on_start: bool,
    /// Tabs with their splits and names (replaces open_pages).
    pub tabs: Vec<TabPage>,
    /// Pop-out windows with their splits, where they were and how big.
    pub popups: Vec<SavedPopup>,
    /// The tab that was shown (its first split), shown again at start.
    pub active_tab: String,
    /// Chatterino pages: Nicknames (user -> name), Commands, Highlights, Ignores, Live Notifications.
    pub nicknames: Vec<(String, String)>,
    pub commands: Vec<CustomCommand>,
    pub highlight_phrases: Vec<HighlightRule>,
    pub highlight_users: Vec<HighlightRule>,
    pub ignore_phrases: Vec<String>,
    pub ignore_users: Vec<String>,
    pub notify_channels: Vec<String>,
    /// Also notify for every followed / listed channel that goes live.
    pub notify_all: bool,
    pub notify_flash: bool,
    /// Look up every followed / listed / joined Twitch channel on Kick, YouTube and TikTok
    /// by its name, and list it there when live (even without following it there).
    pub match_names: bool,
    /// What those lookups found: Twitch login -> its other channels.
    pub matched: HashMap<String, Links>,
    /// The follow list from the last check (offline channels too), for name matching.
    pub follows: Vec<String>,
    /// Settings > Customization (chatterino7 / Moltorino appearance).
    pub appearance: crate::style::Appearance,
    /// Chatterino's message settings: a platform badge before each message, bold and
    /// coloured user names, how many messages a chat keeps.
    pub platform_badges: bool,
    pub bold_names: bool,
    pub user_colors: bool,
    pub message_limit: usize,
    /// Chatterino's completion: suggestions while typing :emote / @user, and Tab completion.
    pub completion_popup: bool,
    pub tab_completion: bool,
    /// Moltorino's emote carousel: emote suggestions as a row of pictures that slides with
    /// each Tab press (instead of a list), also while Tab cycles through matches.
    pub emote_carousel: bool,
    /// Spellcheck in the message box (English), and the own words added to it.
    pub spellcheck: bool,
    pub spell_words: Vec<String>,
    /// The spellcheck's languages (spell::LANGUAGES codes; "en" is built in).
    pub spell_languages: Vec<String>,
    /// Links in chat: a preview (title, picture) when the mouse is over one.
    pub link_previews: bool,
    /// Moltorino's translation: the language messages are translated to, the service
    /// ("Google", no key needed, or "DeepL" with your own key, never in backups) and the
    /// tabs whose new messages are translated as they arrive.
    pub translate_to: String,
    pub translate_provider: String,
    #[serde(with = "crate::secret")]
    pub deepl_key: String,
    pub auto_translate: Vec<String>,
    /// The message length counter and the live dot on tabs.
    pub input_counter: bool,
    pub tab_live_dot: bool,
    /// Highlights > Badges and > Blacklisted Users; play the sound while Yaperino is focused.
    pub highlight_badges: Vec<HighlightRule>,
    pub highlight_blacklist: Vec<String>,
    pub highlight_sound_focused: bool,
    /// Ignores > Messages (replaces the plain ignore_phrases, which are moved in once).
    pub ignore_rules: Vec<IgnoreRule>,
    /// Filters, the filters each split uses (tab key -> filter names), and whether one's own
    /// messages are always shown.
    pub filters: Vec<FilterDef>,
    pub split_filters: HashMap<String, Vec<String>>,
    pub filters_skip_own: bool,
    /// Moderation > Logs: chat logs as text files per channel and day.
    pub logging: bool,
    /// Settings Manager: a backup of the settings once a day (the last 10 are kept).
    pub auto_backup: bool,
    pub log_dir: String,
    pub log_seconds: bool,
    pub log_only_listed: bool,
    pub log_channels: Vec<String>,
    /// Live Notifications > Options.
    pub notify_sound_selected: bool,
    pub notify_sound_all: bool,
    pub notify_suppress_startup: bool,
    /// General > Interface: tab visibility, always on top, start with Windows.
    pub tab_live_only: bool,
    /// Hide all tabs (Chatterino's Ctrl+U "Toggle tab visibility").
    pub tabs_hidden: bool,
    /// Chatterino's "Lock tab layout": no tab can be moved or closed.
    pub tabs_locked: bool,
    /// Moltorino: no padlock or close-button space on tabs while the layout is locked.
    pub tabs_hide_lock: bool,
    /// Moltorino: thinner tab lines and tighter tab spacing.
    pub tabs_compact: bool,
    /// Collapsed tab groups (their tabs hidden but the shown one).
    pub collapsed_groups: Vec<String>,
    /// Moltorino /hide: users whose messages are hidden here (not blocked, not banned).
    pub hidden_users: Vec<String>,
    /// Moltorino message source display: a platform-coloured background behind messages.
    pub source_background: bool,
    /// Collapse a user's identical message sent again right after into one line with ×N.
    pub collapse_repeats: bool,
    /// Chatterino: load the recent chat history when a Twitch chat opens
    /// (recent-messages.robotty.de).
    pub load_history: bool,
    /// Settings > Hotkeys: action id -> keys, where the person changed them (empty = none).
    pub hotkeys: HashMap<String, String>,
    /// Moderation > Moderation buttons / User Timeout Buttons.
    pub mod_buttons: bool,
    pub timeout_buttons: Vec<String>,
    /// Chatterino's moderation mode (the sword in a split's header): Twitch channels that show
    /// the moderation buttons in front of every message.
    pub mod_mode: Vec<String>,
    /// Live Notifications > Show notification (Windows), and what clicking it does.
    pub notify_toast: bool,
    pub notify_click: String,
    /// External tools > Image Uploader (Chatterino's): paste an image into a message box.
    pub uploader_enabled: bool,
    pub uploader_url: String,
    pub uploader_field: String,
    pub uploader_headers: String,
    pub uploader_link: String,
    pub uploader_delete: String,
    pub always_on_top: bool,
    /// Moltorino "Hide to tray": closing the window hides it to the tray (Windows).
    pub hide_to_tray: bool,
    pub start_with_windows: bool,
    /// External tools > Custom stream player: a URI scheme put before the stream's address.
    pub custom_player: String,
    /// Plugins: on/off for all, and the ones switched on.
    pub plugins_enabled: bool,
    pub enabled_plugins: Vec<String>,
    /// Emote window > Favourite: (name, url, provider label).
    pub emote_favourites: Vec<(String, String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AccountMode {
    /// From older versions (read Moltorino's sign-in); now treated as Device.
    Moltorino,
    /// This app's own Twitch accounts (the current one).
    Device,
    /// No account: read-only chat, live list from the channel list only.
    Off,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sort: SortMode::Viewers,
            extra: Vec::new(),
            account: AccountMode::Device,
            device: SavedDevice::default(),
            twitch_accounts: Vec::new(),
            current_twitch: String::new(),
            twitch_client_id: String::new(),
            fav_channels: HashSet::new(),
            fav_games: HashSet::new(),
            fav_first: false,
            favs_only: false,
            links: HashMap::new(),
            use_moltorino_kick: true,
            check_updates: true,
            refresh_secs: REFRESH_SECS,
            chat_font: 13.0,
            timestamps: true,
            restore_tabs: true,
            open_tabs: Vec::new(),
            streamlink: Default::default(),
            youtube: Default::default(),
            kick: Default::default(),
            emote_scale: 1.0,
            show_emote_images: true,
            emote_tooltips: true,
            animate_emotes: true,
            animate_only_focused: false,
            show_badges: true,
            emotes_off: [false; 3],
            recent_emotes: Vec::new(),
            recent_limit: 30,
            close_menu_on_pick: false,
            alternate_bg: false,
            separators: false,
            highlight_mentions: true,
            group_by_platform: true,
            live_tabs: false,
            header_viewers: true,
            header_uptime: true,
            header_title: true,
            header_game: true,
            open_pages: Vec::new(),
            live_on_start: false,
            tabs: Vec::new(),
            popups: Vec::new(),
            active_tab: String::new(),
            nicknames: Vec::new(),
            commands: Vec::new(),
            highlight_phrases: Vec::new(),
            highlight_users: Vec::new(),
            ignore_phrases: Vec::new(),
            ignore_users: Vec::new(),
            notify_channels: Vec::new(),
            notify_all: false,
            notify_flash: true,
            match_names: true,
            matched: HashMap::new(),
            follows: Vec::new(),
            appearance: Default::default(),
            platform_badges: true,
            bold_names: true,
            user_colors: true,
            message_limit: MAX_CHAT_LINES,
            completion_popup: true,
            tab_completion: true,
            emote_carousel: true,
            spellcheck: true,
            spell_words: Vec::new(),
            spell_languages: vec!["en".into()],
            link_previews: true,
            translate_to: "en".into(),
            translate_provider: "Google".into(),
            deepl_key: String::new(),
            auto_translate: Vec::new(),
            input_counter: true,
            tab_live_dot: true,
            highlight_badges: Vec::new(),
            highlight_blacklist: Vec::new(),
            highlight_sound_focused: false,
            ignore_rules: Vec::new(),
            filters: Vec::new(),
            split_filters: HashMap::new(),
            filters_skip_own: true,
            logging: false,
            auto_backup: true,
            log_dir: String::new(),
            log_seconds: true,
            log_only_listed: false,
            log_channels: Vec::new(),
            notify_sound_selected: false,
            notify_sound_all: false,
            notify_suppress_startup: true,
            tab_live_only: false,
            tabs_hidden: false,
            tabs_locked: false,
            tabs_hide_lock: false,
            tabs_compact: false,
            collapsed_groups: Vec::new(),
            hidden_users: Vec::new(),
            source_background: false,
            collapse_repeats: false,
            load_history: true,
            hotkeys: HashMap::new(),
            mod_buttons: false,
            mod_mode: Vec::new(),
            notify_toast: false,
            notify_click: "Open chat tab".into(),
            uploader_enabled: false,
            uploader_url: "https://kappa.lol/api/upload".into(),
            uploader_field: "file".into(),
            uploader_headers: String::new(),
            uploader_link: "{link}".into(),
            uploader_delete: "{delete}".into(),
            timeout_buttons: ["1s", "30s", "1m", "5m", "30m", "1h", "1d", "1w"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            always_on_top: false,
            hide_to_tray: false,
            start_with_windows: false,
            custom_player: String::new(),
            plugins_enabled: false,
            enabled_plugins: Vec::new(),
            emote_favourites: Vec::new(),
        }
    }
}

/// A tab of the main window (or of a pop-out window): its splits and an optional name.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TabPage {
    pub splits: Vec<String>,
    /// Set with "Rename tab"; empty = the channel names.
    pub title: String,
    /// "Lock tab": it can't be closed or moved.
    pub locked: bool,
    /// Moltorino custom tab colour (a line on the tab).
    pub color: Option<[u8; 3]>,
    /// Moltorino "Always visible": shown even when only live tabs are shown.
    pub always_visible: bool,
    /// Moltorino tab group (tab menu > Move to group); empty = none.
    pub group: String,
}

/// A pop-out window as saved: its tab, and its place and size on screen (points).
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedPopup {
    pub page: TabPage,
    pub pos: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
}

impl TabPage {
    pub fn new(key: &str) -> Self {
        Self {
            splits: vec![key.to_string()],
            ..Default::default()
        }
    }
}

/// A highlight rule (Chatterino's Highlights page): phrase or user, and a colour.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HighlightRule {
    pub pattern: String,
    pub color: [u8; 3],
    pub enabled: bool,
    /// Chatterino's columns: Enable regex, Case-sensitive, Flash taskbar, Play sound.
    pub regex: bool,
    pub case_sensitive: bool,
    pub flash: bool,
    pub sound: bool,
}

impl Default for HighlightRule {
    fn default() -> Self {
        Self {
            pattern: String::new(),
            color: [0x7f, 0x3f, 0x49],
            enabled: true,
            regex: false,
            case_sensitive: false,
            flash: false,
            sound: false,
        }
    }
}

/// An ignore rule (Chatterino's Ignores > Messages): Pattern, Regex, Case-sensitive, Block,
/// Replacement.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct IgnoreRule {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    /// Drop the message (otherwise what matched is replaced).
    pub block: bool,
    pub replacement: String,
}

/// A named filter (Chatterino's Filters page); splits pick filters in their menu.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FilterDef {
    pub name: String,
    pub filter: String,
}

/// A custom command (Chatterino's Commands page): /trigger -> text with {1}, {1+}, {channel}.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CustomCommand {
    pub trigger: String,
    pub text: String,
}
