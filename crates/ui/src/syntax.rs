//! Syntax colouring of code (S67): the lines of a diff, of a blame and of the read-only panes of
//! the conflict editor, coloured by the language of the file name.
//!
//! The grammars are the Sublime Text ones bundled with `syntect` (pure-Rust regex engine, no C).
//! Loading them and colouring a file take time, so neither runs in a frame: whoever builds a
//! document puts the lines to colour in a [`Colours`] slot ([`Colours::new`]), the tab hands its
//! job to the platform ([`Colours::job`], `Tab::start_colouring`) and the rows are drawn plain
//! until the job fills the slot. The grammars are loaded once, by the first job.
//!
//! A colour is a [`Class`] (keyword, string, comment...), not an RGB value: the theme gives each
//! class a colour that reads on the backgrounds of the diff in the light and in the dark theme
//! (`theme::code`), so a coloured document stays right when the theme changes.
//!
//! Each [`Sequence`] is coloured from a fresh state: the two sides of a diff hunk (old lines,
//! new lines) are coloured on their own, since a hunk starts anywhere in the file. A line over
//! [`MAX_LINE_BYTES`] stays plain (and is skipped by the parser), and so does a whole document
//! over [`MAX_TEXT_BYTES`].

use crate::diff::{DisplayLine, MAX_LINE_COLS, TAB_WIDTH};
use std::ops::Range;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use syntect::highlighting::{
    Color, HighlightState, Highlighter, RangedHighlightIterator, ScopeSelectors, StyleModifier,
    Theme, ThemeItem, ThemeSettings,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

/// Lines longer than this (in bytes) stay plain: the grammars' regexes are slow on minified
/// files, and nobody reads a line that long.
pub(crate) const MAX_LINE_BYTES: usize = 1_000;

/// Documents with more text than this (in bytes, all sequences together) stay plain: colouring
/// them would keep a thread busy for seconds.
pub(crate) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

/// What a piece of code is, as the theme colours it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Class {
    Keyword,
    String,
    Comment,
    /// Numbers, `true`, `None`, character literals, constants.
    Constant,
    Function,
    /// Types, classes, attributes of a tag.
    Type,
}

impl Class {
    const ALL: [Class; 6] = [
        Class::Keyword,
        Class::String,
        Class::Comment,
        Class::Constant,
        Class::Function,
        Class::Type,
    ];

    /// The class carried in the red channel of the synthetic theme (0: plain text).
    fn code(self) -> u8 {
        match self {
            Class::Keyword => 1,
            Class::String => 2,
            Class::Comment => 3,
            Class::Constant => 4,
            Class::Function => 5,
            Class::Type => 6,
        }
    }

    fn of_code(code: u8) -> Option<Class> {
        Class::ALL.into_iter().find(|c| c.code() == code)
    }

    /// The scopes (Sublime selectors) of the class.
    fn selectors(self) -> &'static str {
        match self {
            Class::Keyword => "keyword, storage, entity.name.tag, markup.heading",
            Class::String => "string, markup.raw",
            Class::Comment => "comment",
            Class::Constant => "constant, support.constant, variable.other.constant",
            Class::Function => "entity.name.function, support.function, variable.function",
            Class::Type => {
                "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, \
                 entity.name.trait, entity.name.impl, support.type, support.class, \
                 entity.other.inherited-class, entity.other.attribute-name"
            }
        }
    }
}

/// A coloured run of a line, in the columns [`crate::diff::display_line`] draws it in.
pub(crate) type Span = (Range<usize>, Class);

/// The coloured runs of a line; empty or absent: plain.
pub(crate) type Spans = Box<[Span]>;

/// Lines coloured one after the other from a fresh state; each one goes to line `l` of part
/// `part` of the result, or nowhere (`None`): read only for the state of the lines after it (the
/// context lines of the old side of a hunk, which show the colours of the new side). A diff
/// hunk is a part with two sequences (old and new lines).
#[derive(Debug, Default)]
pub(crate) struct Sequence {
    pub part: usize,
    pub lines: Vec<(Option<usize>, String)>,
}

/// What a job colours: the file name (for the language) and the sequences.
#[derive(Debug)]
struct Input {
    name: String,
    sequences: Vec<Sequence>,
}

/// The colours of a document, filled by a job off the UI thread, line by line from the top:
/// until a line is coloured (and for a file in no known language, too large, or with colouring
/// off) it is plain. Cloned documents share it; it is not part of what a document is (two
/// documents are equal whatever their colours). Dropping the last document stops its job.
#[derive(Clone, Default)]
pub(crate) struct Colours(Arc<Slot>);

#[derive(Default)]
struct Slot {
    /// The lines to colour, until a job takes them.
    input: Mutex<Option<Input>>,
    /// A job took them.
    started: AtomicBool,
    /// The job is over.
    finished: AtomicBool,
    /// Per part, per line, its runs once coloured (never set: plain).
    lines: Vec<Vec<OnceLock<Spans>>>,
}

/// How often a running job asks for a frame, to show the lines coloured so far.
const SHOW_EVERY: Duration = Duration::from_millis(100);

impl Colours {
    /// The colours of the lines of `sequences`, for a file called `name` (its path: only the
    /// last component counts) whose parts have `parts[p]` lines. Nothing to colour (no lines,
    /// or more text than [`MAX_TEXT_BYTES`]): the document stays plain and no job starts.
    pub(crate) fn new(name: &str, parts: &[usize], sequences: Vec<Sequence>) -> Self {
        let bytes: usize = sequences
            .iter()
            .flat_map(|s| s.lines.iter().map(|(_, l)| l.len()))
            .sum();
        if bytes == 0 || bytes > MAX_TEXT_BYTES {
            return Self::default();
        }
        let input = Input {
            name: name.to_owned(),
            sequences,
        };
        Self(Arc::new(Slot {
            input: Mutex::new(Some(input)),
            lines: parts
                .iter()
                .map(|&n| std::iter::repeat_with(OnceLock::new).take(n).collect())
                .collect(),
            ..Slot::default()
        }))
    }

    /// One sequence of `lines` in part 0: a whole file (blame, a conflict pane).
    pub(crate) fn of_file(name: &str, lines: impl IntoIterator<Item = String>) -> Self {
        let lines: Vec<(Option<usize>, String)> = lines
            .into_iter()
            .enumerate()
            .map(|(l, text)| (Some(l), text))
            .collect();
        let count = lines.len();
        Self::new(name, &[count], vec![Sequence { part: 0, lines }])
    }

    /// The job that colours the document, the first time it is asked for (`None` afterwards,
    /// or with nothing to colour). It runs off the UI thread and calls `show` (to ask for a
    /// frame) every [`SHOW_EVERY`] while it colours and when it ends.
    pub(crate) fn job(&self, show: impl Fn() + Send + 'static) -> Option<Box<dyn FnOnce() + Send>> {
        if self.0.started.load(Ordering::Acquire) {
            return None;
        }
        let input = self
            .0
            .input
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        self.0.started.store(true, Ordering::Release);
        let slot = Arc::clone(&self.0);
        Some(Box::new(move || {
            colour(&input, &slot, &show);
            slot.finished.store(true, Ordering::Release);
            show();
        }))
    }

    /// The job has ended: every line that gets colours has them.
    pub(crate) fn is_ready(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
    }

    /// The runs of line `line` of part `part`; `None`: plain (or not coloured yet).
    pub(crate) fn line(&self, part: usize, line: usize) -> Option<&[Span]> {
        self.0.lines.get(part)?.get(line)?.get().map(|s| &**s)
    }
}

impl std::fmt::Debug for Colours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Colours")
            .field("ready", &self.is_ready())
            .finish()
    }
}

impl PartialEq for Colours {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Colours {}

/// The grammars, loaded by the first job that needs them.
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// The theme that writes the [`Class`] of each scope in the red channel.
fn classes() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let item = |selectors: &str, code: u8| {
            Some(ThemeItem {
                scope: ScopeSelectors::from_str(selectors).ok()?,
                style: StyleModifier {
                    foreground: Some(Color {
                        r: code,
                        g: 0,
                        b: 0,
                        a: 255,
                    }),
                    ..StyleModifier::default()
                },
            })
        };
        let mut scopes: Vec<ThemeItem> = Class::ALL
            .into_iter()
            .filter_map(|c| item(c.selectors(), c.code()))
            .collect();
        // Operators stay plain, though under `keyword`.
        scopes.extend(item("keyword.operator", 0));
        Theme {
            settings: ThemeSettings {
                foreground: Some(Color::BLACK),
                ..ThemeSettings::default()
            },
            scopes,
            ..Theme::default()
        }
    })
}

/// The grammar of a file called `name`: by its whole name (`Makefile`), then by its extension.
fn language(name: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let file = name.rsplit('/').next().unwrap_or(name);
    let found = set.find_syntax_by_extension(file).or_else(|| {
        let (_, extension) = file.rsplit_once('.')?;
        set.find_syntax_by_extension(extension)
            .or_else(|| set.find_syntax_by_extension(&extension.to_ascii_lowercase()))
    })?;
    (found.name != "Plain Text").then_some(found)
}

/// The name of the language of a file called `name`, if one is known.
#[cfg(test)]
pub(crate) fn language_name(name: &str) -> Option<&'static str> {
    language(name).map(|s| s.name.as_str())
}

/// Colours the lines of `input` into `slot`, calling `show` every [`SHOW_EVERY`]. Stops early
/// when nobody else holds the slot any more (the document was closed).
fn colour(input: &Input, slot: &Arc<Slot>, show: &dyn Fn()) {
    let Some(syntax) = language(&input.name) else {
        return;
    };
    let set = syntaxes();
    let highlighter = Highlighter::new(classes());
    let mut shown = Instant::now();
    let mut text = String::new();
    for sequence in &input.sequences {
        let mut parse = ParseState::new(syntax);
        let mut highlight = HighlightState::new(&highlighter, ScopeStack::new());
        for (n, (index, line)) in sequence.lines.iter().enumerate() {
            if n % 64 == 0 {
                if Arc::strong_count(slot) == 1 {
                    return;
                }
                if shown.elapsed() >= SHOW_EVERY {
                    show();
                    shown = Instant::now();
                }
            }
            if line.len() > MAX_LINE_BYTES {
                continue;
            }
            text.clear();
            text.push_str(line);
            text.push('\n');
            let Ok(ops) = parse.parse_line(&text, set) else {
                // A grammar that fails: the rest of this sequence stays plain.
                break;
            };
            let runs: Vec<(Range<usize>, Class)> =
                RangedHighlightIterator::new(&mut highlight, &ops, &text, &highlighter)
                    .filter_map(|(style, _, range)| {
                        let class = Class::of_code(style.foreground.r)?;
                        let end = range.end.min(line.len());
                        (range.start < end).then_some((range.start..end, class))
                    })
                    .collect();
            let Some(index) = index else { continue };
            if runs.is_empty() {
                continue;
            }
            let spans = to_columns(line, &runs);
            if let Some(cell) = slot
                .lines
                .get(sequence.part)
                .and_then(|part| part.get(*index))
            {
                let _ = cell.set(spans.into_boxed_slice());
            }
        }
    }
}

/// The byte ranges `runs` of `line` as the columns [`crate::diff::display_line`] puts them in
/// (tabs expanded, control characters two columns wide, nothing past the cut); runs of the same
/// class next to each other are joined.
fn to_columns(line: &str, runs: &[(Range<usize>, Class)]) -> Vec<Span> {
    let mut column_at = Vec::with_capacity(line.len() + 1);
    let mut cols = 0;
    for (i, c) in line.char_indices() {
        column_at.resize(i, cols);
        column_at.push(cols);
        cols += match c {
            '\t' => TAB_WIDTH - cols % TAB_WIDTH,
            c if c.is_ascii_control() => 2,
            _ => 1,
        };
    }
    column_at.resize(line.len() + 1, cols);
    let mut out: Vec<Span> = Vec::with_capacity(runs.len());
    for (range, class) in runs {
        let start = column_at[range.start].min(MAX_LINE_COLS);
        let end = column_at[range.end].min(MAX_LINE_COLS);
        if start >= end {
            continue;
        }
        match out.last_mut() {
            Some((last, c)) if c == class && last.end == start => last.end = end,
            _ => out.push((start..end, *class)),
        }
    }
    out
}

/// How a piece of a drawn line is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tint {
    /// The text colour.
    Plain,
    /// A control character or the cut sign: weak text.
    Weak,
    Code(Class),
}

/// The pieces of a line as [`crate::diff::display_line`] shows it, each with its tint: the
/// special characters stay weak, the rest takes the class of the run it is in.
pub(crate) fn pieces<'a>(shown: &'a DisplayLine, spans: &[Span]) -> Vec<(&'a str, Tint)> {
    let mut out = Vec::new();
    let mut col = 0;
    let mut next = 0;
    for (text, special) in &shown.spans {
        let width = text.chars().count();
        if *special || spans.is_empty() {
            out.push((
                text.as_str(),
                if *special { Tint::Weak } else { Tint::Plain },
            ));
            col += width;
            continue;
        }
        // Every char of a display line is one column.
        let mut rest = text.as_str();
        let mut at = col;
        let end_col = col + width;
        while at < end_col {
            while next < spans.len() && spans[next].0.end <= at {
                next += 1;
            }
            let (until, tint) = match spans.get(next) {
                Some((range, class)) if range.start <= at => {
                    (range.end.min(end_col), Tint::Code(*class))
                }
                Some((range, _)) => (range.start.min(end_col), Tint::Plain),
                None => (end_col, Tint::Plain),
            };
            let bytes = rest
                .char_indices()
                .nth(until - at)
                .map_or(rest.len(), |(i, _)| i);
            let (piece, after) = rest.split_at(bytes);
            out.push((piece, tint));
            rest = after;
            at = until;
        }
        col = end_col;
    }
    out
}

#[cfg(test)]
#[path = "syntax_tests.rs"]
mod tests;
