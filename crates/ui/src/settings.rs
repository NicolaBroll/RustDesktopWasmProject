//! The app's preferences (theme, language, diff layout and options, automatic fetch, UI scale,
//! dates of the commit list), the "Settings…" window that changes them and their persistence between launches.
//!
//! They live in the eframe storage under their own key, next to the tabs, and never go through
//! the `Registry`: they do not touch the repo. Every field has a default and unknown fields or
//! values are ignored, so a save from an older or newer version keeps working.
//!
//! Adding a setting: a field of [`Settings`], a variant of [`Change`] (the window, a menu or a
//! view push it in an [`Action::Change`]) and its row in the section that shows it. Adding
//! a section: a variant of [`Section`] and its arm in `view/settings_view.rs`.
//!
//! The "Git" section is not a setting of the app: it shows git's own `user.name` and
//! `user.email`, read and saved through the `Registry` ([`crate::identity`], S65).

use project_engine::{DiffOptions, DiffWhitespace, Platform};
use project_i18n::Lang;
use serde::{Deserialize, Serialize};

/// The actions of this area, applied by [`App`](crate::App).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Opens the "Settings…" window.
    Open,
    /// Closes it.
    Close,
    /// Shows that section of the window.
    Section(Section),
    /// Changes a setting (from the window, the theme menu or the diff view).
    Change(Change),
    /// "Set name and email…" of a commit that failed without them: opens the window on the
    /// "Git" section, the keyboard in its first empty field.
    SetIdentity,
    /// The form of the "Git" section.
    Identity(crate::identity::Action),
}

/// Opens the window (Ctrl+, or Cmd+, on macOS).
pub(crate) const SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Comma);

/// Key of the settings in the eframe storage.
pub(crate) const KEY: &str = "settings";

/// Where egui kept the diff layout before it was a setting (read once, to carry it over).
const OLD_DIFF_SPLIT: &str = "diff-split";

/// Light, dark or as the system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub(crate) enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub(crate) const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub(crate) fn preference(self) -> egui::ThemePreference {
        match self {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        }
    }

    fn from_preference(preference: egui::ThemePreference) -> Self {
        match preference {
            egui::ThemePreference::System => Theme::System,
            egui::ThemePreference::Light => Theme::Light,
            egui::ThemePreference::Dark => Theme::Dark,
        }
    }
}

/// An unknown value (a newer version's) is the default.
impl From<String> for Theme {
    fn from(value: String) -> Self {
        match value.as_str() {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => Theme::System,
        }
    }
}

impl From<Theme> for &'static str {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }
}

/// The UI language: as the system, or one of [`Lang`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub(crate) enum Language {
    #[default]
    System,
    Fixed(Lang),
}

impl Language {
    pub(crate) const ALL: [Language; 3] = [
        Language::System,
        Language::Fixed(Lang::It),
        Language::Fixed(Lang::En),
    ];

    /// The language to show: the system's if it is one of ours, otherwise English.
    pub(crate) fn resolve(self, system: Option<&str>) -> Lang {
        match self {
            Language::Fixed(lang) => lang,
            Language::System => system
                .and_then(|code| Lang::ALL.into_iter().find(|l| l.code() == code))
                .unwrap_or(Lang::En),
        }
    }
}

impl From<String> for Language {
    fn from(value: String) -> Self {
        Lang::ALL
            .into_iter()
            .find(|l| l.code() == value)
            .map_or(Language::System, Language::Fixed)
    }
}

impl From<Language> for &'static str {
    fn from(language: Language) -> Self {
        match language {
            Language::System => "system",
            Language::Fixed(lang) => lang.code(),
        }
    }
}

/// How often every open tab runs `remote.fetch` on its own (S50): off, 1, 5 or 15 minutes. Saved
/// as minutes (`0`: off); an unknown number (a newer version's) is the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub(crate) enum FetchInterval {
    Off,
    One,
    #[default]
    Five,
    Fifteen,
}

impl FetchInterval {
    pub(crate) const ALL: [FetchInterval; 4] = [
        FetchInterval::Off,
        FetchInterval::One,
        FetchInterval::Five,
        FetchInterval::Fifteen,
    ];

    pub(crate) fn minutes(self) -> u32 {
        match self {
            FetchInterval::Off => 0,
            FetchInterval::One => 1,
            FetchInterval::Five => 5,
            FetchInterval::Fifteen => 15,
        }
    }

    /// The wait between two automatic fetches; `None`: off.
    pub(crate) fn duration(self) -> Option<std::time::Duration> {
        match self.minutes() {
            0 => None,
            m => Some(std::time::Duration::from_secs(u64::from(m) * 60)),
        }
    }
}

impl From<u32> for FetchInterval {
    fn from(minutes: u32) -> Self {
        FetchInterval::ALL
            .into_iter()
            .find(|i| i.minutes() == minutes)
            .unwrap_or_default()
    }
}

impl From<FetchInterval> for u32 {
    fn from(interval: FetchInterval) -> Self {
        interval.minutes()
    }
}

/// The size of the whole UI in percent, from [`Scale::MIN`] to [`Scale::MAX`] in steps of
/// [`Scale::STEP`] (Ctrl+= / Ctrl+- / Ctrl+0 too). Saved as the percent; a value out of range or
/// off the steps (a newer version's) is the default, 100%.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub(crate) struct Scale(u32);

impl Scale {
    pub(crate) const MIN: u32 = 90;
    pub(crate) const MAX: u32 = 150;
    pub(crate) const STEP: u32 = 10;
    /// 100%.
    pub(crate) const NORMAL: Scale = Scale(100);

    pub(crate) fn percent(self) -> u32 {
        self.0
    }

    /// Every value, from the smallest.
    pub(crate) fn all() -> impl Iterator<Item = Scale> {
        (Self::MIN..=Self::MAX)
            .step_by(Self::STEP as usize)
            .map(Scale)
    }

    /// The egui zoom factor.
    pub(crate) fn factor(self) -> f32 {
        // At most 150: exact in an f32.
        u16::try_from(self.0).map_or(1.0, f32::from) / 100.0
    }

    /// One step larger, up to the maximum.
    pub(crate) fn larger(self) -> Scale {
        Scale((self.0 + Self::STEP).min(Self::MAX))
    }

    /// One step smaller, down to the minimum.
    pub(crate) fn smaller(self) -> Scale {
        Scale(self.0.saturating_sub(Self::STEP).max(Self::MIN))
    }
}

impl Default for Scale {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl From<u32> for Scale {
    fn from(percent: u32) -> Self {
        Scale::all().find(|s| s.0 == percent).unwrap_or_default()
    }
}

impl From<Scale> for u32 {
    fn from(scale: Scale) -> Self {
        scale.0
    }
}

/// How the commit list writes dates: `2023-11-14 22:13` or "3 h ago".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub(crate) enum DateFormat {
    #[default]
    Absolute,
    Relative,
}

impl DateFormat {
    pub(crate) const ALL: [DateFormat; 2] = [DateFormat::Absolute, DateFormat::Relative];
}

impl From<String> for DateFormat {
    fn from(value: String) -> Self {
        match value.as_str() {
            "relative" => DateFormat::Relative,
            _ => DateFormat::Absolute,
        }
    }
}

impl From<DateFormat> for &'static str {
    fn from(format: DateFormat) -> Self {
        match format {
            DateFormat::Absolute => "absolute",
            DateFormat::Relative => "relative",
        }
    }
}

/// Whether the diffs show whitespace differences (S66): the `"whitespace"` parameter of
/// `diff.*`. Saved by name; an unknown name (a newer version's) is the default, shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub(crate) enum Whitespace {
    #[default]
    Show,
    /// Changes in the amount of whitespace are ignored (`git diff -b`).
    IgnoreChange,
    /// All whitespace is ignored (`git diff -w`).
    IgnoreAll,
}

impl Whitespace {
    /// The value the engine takes.
    pub(crate) fn engine(self) -> DiffWhitespace {
        match self {
            Whitespace::Show => DiffWhitespace::Show,
            Whitespace::IgnoreChange => DiffWhitespace::IgnoreChange,
            Whitespace::IgnoreAll => DiffWhitespace::IgnoreAll,
        }
    }
}

impl From<String> for Whitespace {
    fn from(value: String) -> Self {
        match value.as_str() {
            "ignore_change" => Whitespace::IgnoreChange,
            "ignore_all" => Whitespace::IgnoreAll,
            _ => Whitespace::Show,
        }
    }
}

impl From<Whitespace> for &'static str {
    fn from(whitespace: Whitespace) -> Self {
        match whitespace {
            Whitespace::Show => "show",
            Whitespace::IgnoreChange => "ignore_change",
            Whitespace::IgnoreAll => "ignore_all",
        }
    }
}

/// The context lines around each change of a diff (S66): 3, 10, 25 or the whole file. Saved as
/// the number of lines; any other number (out of range, a newer version's) is the default, 3.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub(crate) enum Context {
    #[default]
    Three,
    Ten,
    TwentyFive,
    /// The largest context the engine takes: in practice the whole file.
    WholeFile,
}

impl Context {
    pub(crate) const ALL: [Context; 4] = [
        Context::Three,
        Context::Ten,
        Context::TwentyFive,
        Context::WholeFile,
    ];

    /// The `"context"` parameter of `diff.*` and of the line commands.
    pub(crate) fn lines(self) -> u32 {
        match self {
            Context::Three => DiffOptions::DEFAULT_CONTEXT,
            Context::Ten => 10,
            Context::TwentyFive => 25,
            Context::WholeFile => DiffOptions::MAX_CONTEXT,
        }
    }
}

impl From<u32> for Context {
    fn from(lines: u32) -> Self {
        Context::ALL
            .into_iter()
            .find(|c| c.lines() == lines)
            .unwrap_or_default()
    }
}

impl From<Context> for u32 {
    fn from(context: Context) -> Self {
        context.lines()
    }
}

/// What survives between launches; missing fields take their default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub theme: Theme,
    pub language: Language,
    /// The diff side by side (`true`) or unified.
    pub diff_split: bool,
    /// The automatic fetch of every tab.
    pub fetch_minutes: FetchInterval,
    /// The size of the UI.
    pub scale: Scale,
    /// The dates of the commit list.
    pub dates: DateFormat,
    /// "Don't ask again" in the confirmation of "Check out this commit" (detached HEAD).
    pub skip_detach_confirm: bool,
    /// The "External editor" command line (S60): `{file}` stands for the file's path; blank: the
    /// system's default application (see `Platform::open_file`).
    pub editor: String,
    /// Whitespace differences in the diffs: shown or ignored.
    pub diff_whitespace: Whitespace,
    /// The context lines of the diffs.
    pub diff_context: Context,
    /// "Colour the code in diffs" (S67): diff, blame and conflict panes coloured by language.
    pub colour_code: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            language: Language::default(),
            diff_split: false,
            fetch_minutes: FetchInterval::default(),
            scale: Scale::default(),
            dates: DateFormat::default(),
            skip_detach_confirm: false,
            editor: String::new(),
            diff_whitespace: Whitespace::default(),
            diff_context: Context::default(),
            colour_code: true,
        }
    }
}

/// The settings the diff view draws: its layout and the options chosen in its menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DiffPrefs {
    /// Side by side (`true`) or unified: the toolbar changes it.
    pub split: bool,
    pub whitespace: Whitespace,
    pub context: Context,
    /// The code is coloured by language (S67).
    pub colour: bool,
}

/// One setting changed, from the window, the theme menu or the diff view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change {
    Theme(Theme),
    Language(Language),
    DiffSplit(bool),
    FetchInterval(FetchInterval),
    Scale(Scale),
    Dates(DateFormat),
    /// Check out a commit without the detached HEAD confirmation.
    SkipDetachConfirm(bool),
    /// The "External editor" command line.
    Editor(String),
    /// Whitespace differences of the diffs shown or ignored (the diff's options menu).
    DiffWhitespace(Whitespace),
    /// The context lines of the diffs (the diff's options menu).
    DiffContext(Context),
    /// "Colour the code in diffs" on or off.
    ColourCode(bool),
}

impl Settings {
    /// The saved settings; without a save (first launch, or a version before the settings) the
    /// theme and diff layout egui kept until then.
    pub(crate) fn load(storage: Option<&dyn eframe::Storage>, ctx: &egui::Context) -> Self {
        if let Some(settings) = storage.and_then(|s| eframe::get_value::<Settings>(s, KEY)) {
            return settings;
        }
        Settings {
            theme: Theme::from_preference(ctx.options(|o| o.theme_preference)),
            language: Language::System,
            diff_split: ctx.data_mut(|d| {
                d.get_persisted::<bool>(egui::Id::unique(OLD_DIFF_SPLIT))
                    .unwrap_or(false)
            }),
            fetch_minutes: FetchInterval::default(),
            scale: Scale::default(),
            dates: DateFormat::default(),
            skip_detach_confirm: false,
            editor: String::new(),
            diff_whitespace: Whitespace::default(),
            diff_context: Context::default(),
            colour_code: true,
        }
    }

    /// How the diff view is laid out and which options its menu shows as chosen.
    pub(crate) fn diff_prefs(&self) -> DiffPrefs {
        DiffPrefs {
            split: self.diff_split,
            whitespace: self.diff_whitespace,
            context: self.diff_context,
            colour: self.colour_code,
        }
    }

    /// The options every diff is asked with (S66): the same for all the tabs and repos.
    pub(crate) fn diff_options(&self) -> DiffOptions {
        DiffOptions {
            whitespace: self.diff_whitespace.engine(),
            context: self.diff_context.lines(),
        }
    }

    pub(crate) fn change(&mut self, change: Change) {
        match change {
            Change::Theme(theme) => self.theme = theme,
            Change::Language(language) => self.language = language,
            Change::DiffSplit(split) => self.diff_split = split,
            Change::FetchInterval(interval) => self.fetch_minutes = interval,
            Change::Scale(scale) => self.scale = scale,
            Change::Dates(dates) => self.dates = dates,
            Change::SkipDetachConfirm(skip) => self.skip_detach_confirm = skip,
            Change::Editor(editor) => self.editor = editor,
            Change::DiffWhitespace(whitespace) => self.diff_whitespace = whitespace,
            Change::DiffContext(context) => self.diff_context = context,
            Change::ColourCode(on) => self.colour_code = on,
        }
    }

    /// Theme, language and scale take effect at once: the texts change from the next frame.
    /// egui's own zoom keys are off: Ctrl+= / Ctrl+- / Ctrl+0 change [`Settings::scale`], so the
    /// setting and the keys agree and the zoom is saved.
    pub(crate) fn apply(&self, ctx: &egui::Context, platform: &dyn Platform) {
        ctx.set_theme(self.theme.preference());
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.set_zoom_factor(self.scale.factor());
        let lang = self.language.resolve(platform.system_language().as_deref());
        project_i18n::set_lang(lang);
        ctx.request_repaint();
    }
}

/// A part of the window, listed on its left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    General,
    Remotes,
    /// Git's name and email ([`crate::identity`]).
    Git,
}

impl Section {
    pub(crate) const ALL: [Section; 3] = [Section::General, Section::Remotes, Section::Git];
}

/// The "Settings…" window: whether it is open and the section shown.
#[derive(Debug, Default)]
pub(crate) struct SettingsBox {
    pub open: bool,
    pub section: Section,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_saved_as_plain_names() {
        let settings = Settings {
            theme: Theme::Dark,
            language: Language::Fixed(Lang::It),
            diff_split: true,
            fetch_minutes: FetchInterval::Fifteen,
            scale: Scale(120),
            dates: DateFormat::Relative,
            skip_detach_confirm: true,
            editor: "code -g '{file}'".to_owned(),
            diff_whitespace: Whitespace::IgnoreAll,
            diff_context: Context::WholeFile,
            colour_code: false,
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            json,
            r#"{"theme":"dark","language":"it","diff_split":true,"fetch_minutes":15,"scale":120,"dates":"relative","skip_detach_confirm":true,"editor":"code -g '{file}'","diff_whitespace":"ignore_all","diff_context":100000,"colour_code":false}"#
        );
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    }

    #[test]
    fn an_old_or_newer_save_keeps_what_it_can() {
        // Before the language and the diff layout existed.
        let old: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(
            old,
            Settings {
                theme: Theme::Light,
                ..Settings::default()
            }
        );
        assert_eq!(old.fetch_minutes, FetchInterval::Five, "default 5 minutes");
        // From a newer version: unknown fields and values are ignored.
        let newer: Settings = serde_json::from_str(
            r#"{"theme":"sepia","language":"de","diff_split":true,"fetch_minutes":7,"scale":95,"dates":"fuzzy","x":1}"#,
        )
        .unwrap();
        assert_eq!(
            newer,
            Settings {
                diff_split: true,
                ..Settings::default()
            }
        );
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }

    /// S67: "Colour the code in diffs" is on by default, in a save from before it too; turned
    /// off it stays off, and the diff view reads it from the prefs.
    #[test]
    fn colour_code_is_on_by_default_and_saved() {
        assert!(Settings::default().colour_code);
        let old: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(old.colour_code, "a save from before S67");
        assert!(old.diff_prefs().colour);
        let mut settings = Settings::default();
        settings.change(Change::ColourCode(false));
        assert!(!settings.diff_prefs().colour);
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert!(!back.colour_code);
    }

    /// S66: the diff options are saved by name and number; a value this version does not know
    /// (another name, a context that is not one of the four, one above the engine's maximum)
    /// is the default, and the other settings are kept.
    #[test]
    fn diff_options_are_saved_and_unknown_values_fall_back() {
        assert_eq!(Settings::default().diff_options(), DiffOptions::default());
        let saved: Settings = serde_json::from_str(
            r#"{"theme":"dark","diff_whitespace":"ignore_change","diff_context":25}"#,
        )
        .unwrap();
        assert_eq!(
            saved.diff_options(),
            DiffOptions {
                whitespace: DiffWhitespace::IgnoreChange,
                context: 25,
            }
        );
        for context in Context::ALL {
            let settings = Settings {
                diff_context: context,
                ..Settings::default()
            };
            let json = serde_json::to_string(&settings).unwrap();
            assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
            assert!(context.lines() <= DiffOptions::MAX_CONTEXT);
        }
        assert_eq!(Context::WholeFile.lines(), DiffOptions::MAX_CONTEXT);
        for bad in [
            r#"{"theme":"dark","diff_whitespace":"ignore_tabs","diff_context":7}"#,
            r#"{"theme":"dark","diff_whitespace":"","diff_context":0}"#,
            r#"{"theme":"dark","diff_whitespace":"IGNORE_ALL","diff_context":4000000000}"#,
        ] {
            let loaded: Settings = serde_json::from_str(bad).unwrap();
            assert_eq!(loaded.diff_options(), DiffOptions::default(), "{bad}");
            assert_eq!(loaded.theme, Theme::Dark, "the rest is kept: {bad}");
        }
    }

    #[test]
    fn fetch_intervals() {
        assert_eq!(FetchInterval::Off.duration(), None);
        assert_eq!(
            FetchInterval::One.duration(),
            Some(std::time::Duration::from_secs(60))
        );
        let off: Settings = serde_json::from_str(r#"{"fetch_minutes":0}"#).unwrap();
        assert_eq!(off.fetch_minutes, FetchInterval::Off);
    }

    #[test]
    fn the_scale_moves_by_steps_within_its_range() {
        assert_eq!(Scale::default().percent(), 100);
        assert_eq!(Scale::NORMAL.larger().percent(), 110);
        assert_eq!(Scale(Scale::MAX).larger().percent(), Scale::MAX);
        assert_eq!(Scale(Scale::MIN).smaller().percent(), Scale::MIN);
        assert_eq!(Scale::NORMAL.smaller().percent(), 90);
        assert_eq!(Scale::all().count(), 7);
        assert!((Scale(150).factor() - 1.5).abs() < f32::EPSILON);
        assert_eq!(Scale::from(300), Scale::NORMAL, "out of range: the default");
    }

    #[test]
    fn the_system_language_falls_back_to_english() {
        assert_eq!(Language::System.resolve(Some("it")), Lang::It);
        assert_eq!(Language::System.resolve(Some("de")), Lang::En);
        assert_eq!(Language::System.resolve(None), Lang::En);
        assert_eq!(Language::Fixed(Lang::En).resolve(Some("it")), Lang::En);
    }

    #[test]
    fn without_a_save_the_theme_and_layout_egui_kept_carry_over() {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::ThemePreference::Dark);
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(OLD_DIFF_SPLIT), true));
        let settings = Settings::load(None, &ctx);
        assert_eq!((settings.theme, settings.diff_split), (Theme::Dark, true));
        assert_eq!(settings.language, Language::System);
    }
}
