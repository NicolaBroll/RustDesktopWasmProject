//! File diff view: which diff to ask for (`diff.commit`, `diff.range`, `diff.worktree` or
//! `diff.index`), which response to show and
//! how to turn it into lines to draw. Data only, no egui: tested with unit tests.
//!
//! Request rules (like the details panel):
//! - a diff is requested when the user opens a file, not on every frame;
//! - every request has a number; a response whose number is not the one of the open diff
//!   (the user opened another file, or closed the view) is discarded.

use crate::format::change_name;
use crate::lines::LineSelection;
use crate::syntax::{self, Colours, Span};
use crate::{Tab, word_diff};
use project_domain::{Change, Diff, FileDiff, LineKind, Oid, RepoPath};
use project_engine::{DiffCommitParams, DiffOptions, DiffParams, DiffRangeParams};
use project_i18n::tr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Opens a file's diff of the selected commit in place of the graph.
    Open(DiffTarget),
    /// [`Action::Open`] from the keyboard (arrows in a file list, Enter on the commit): the
    /// file's row is also brought into view in its list.
    Walk(DiffTarget),
    /// Closes the diff and returns to the graph.
    Close,
    /// Asks again for the open diff after an error.
    Retry,
}

/// Where the diff of a file comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSource {
    /// The commit against its first parent (`diff.commit`).
    Commit(Oid),
    /// Commit `to` against `from`, or with `merge_base` against their merge base (`diff.range`).
    Range {
        from: Oid,
        to: Oid,
        merge_base: bool,
    },
    /// Unstaged changes, working tree against the index (`diff.worktree`).
    Worktree,
    /// Staged changes, index against HEAD (`diff.index`).
    Index,
}

/// The file to show the diff of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    pub source: DiffSource,
    /// The new path of the file (for renames and copies, the destination).
    pub path: RepoPath,
}

impl DiffTarget {
    pub fn commit(commit: Oid, path: RepoPath) -> Self {
        Self {
            source: DiffSource::Commit(commit),
            path,
        }
    }

    /// The command and parameters that request this diff, read with `options` (the diff options
    /// of the settings, S66): always sent, so the answer never depends on the engine's defaults.
    pub fn request(&self, options: DiffOptions) -> (&'static str, serde_json::Value) {
        let path = Some(self.path.clone());
        let whitespace = Some(options.whitespace);
        let context = Some(options.context);
        match self.source {
            DiffSource::Commit(id) => (
                "diff.commit",
                crate::params(DiffCommitParams {
                    id: id.to_string(),
                    path,
                    whitespace,
                    context,
                }),
            ),
            DiffSource::Range {
                from,
                to,
                merge_base,
            } => (
                "diff.range",
                crate::params(DiffRangeParams {
                    from: from.to_string(),
                    to: to.to_string(),
                    merge_base,
                    path,
                    whitespace,
                    context,
                }),
            ),
            DiffSource::Worktree | DiffSource::Index => {
                let id = match self.source {
                    DiffSource::Worktree => "diff.worktree",
                    _ => "diff.index",
                };
                let params = DiffParams {
                    path,
                    whitespace,
                    context,
                };
                (id, crate::params(params))
            }
        }
    }
}

/// The answer of a `diff.*` command as the view reads it: the files (their `digest`, when there
/// is one, is not read: the line commands get the one computed from the file shown, see
/// [`crate::lines::plan`]), the options the engine read the diff with and whether its lines can
/// be staged, unstaged or discarded.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct DiffAnswer {
    files: Vec<FileDiff>,
    options: DiffOptions,
    /// `false` with whitespace ignored; absent otherwise.
    #[serde(default)]
    partial: Option<bool>,
}

impl DiffAnswer {
    /// The document of the diff of `path`.
    pub(crate) fn into_doc(self, path: &RepoPath) -> DiffDoc {
        let partial = self.partial != Some(false) && self.options.partial();
        DiffDoc::new(Diff { files: self.files }, path).with_options(self.options, partial)
    }
}

/// What the view knows about the open diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane<'a> {
    /// No diff open: the graph is in the center.
    Closed,
    Loading(&'a DiffTarget),
    Loaded(&'a DiffTarget, &'a DiffDoc),
    Failed(&'a DiffTarget, &'a str),
}

#[derive(Debug)]
struct Open {
    seq: u64,
    target: DiffTarget,
    answer: Option<Result<DiffDoc, String>>,
    /// Selected lines of the loaded document; cleared when a response brings a different diff.
    selection: LineSelection,
    /// Request `seq` re-reads the loaded diff: until it answers the old one stays on screen.
    reloading: bool,
}

#[derive(Debug, Default)]
pub struct DiffState {
    open: Option<Open>,
    next: u64,
    /// The open file was chosen with the keyboard: its list scrolls to its row at the next
    /// frame ([`DiffState::take_reveal`] after it).
    reveal: bool,
}

impl DiffState {
    /// Opens the diff of `target` and returns the number of the request to send, if needed:
    /// not needed if that diff is already open (loaded or on its way).
    pub fn open(&mut self, target: DiffTarget) -> Option<u64> {
        if let Some(open) = &self.open
            && open.target == target
            && !matches!(open.answer, Some(Err(_)))
        {
            return None;
        }
        let seq = self.next;
        self.next += 1;
        self.open = Some(Open {
            seq,
            target,
            answer: None,
            selection: LineSelection::default(),
            reloading: false,
        });
        Some(seq)
    }

    /// After an error, requests the same diff again: returns the number of the new request.
    pub fn retry(&mut self) -> Option<u64> {
        let target = self.open.as_ref()?.target.clone();
        matches!(self.open.as_ref()?.answer, Some(Err(_)))
            .then(|| self.open(target))
            .flatten()
    }

    /// Requests the open diff even if it is already loaded (the file may have changed): returns
    /// the number of the new request. A loaded diff and its selection stay on screen until the
    /// response arrives (the automatic refresh on focus must not blank the view); after an
    /// error the view shows the loading state.
    pub fn reload(&mut self) -> Option<u64> {
        let open = self.open.as_mut()?;
        open.seq = self.next;
        open.reloading = matches!(open.answer, Some(Ok(_)));
        if !open.reloading {
            open.answer = None;
        }
        self.next += 1;
        Some(open.seq)
    }

    /// A loaded diff is on screen while a newer one is on its way: the lines must not be
    /// written from it.
    pub fn is_reloading(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.reloading)
    }

    /// Closes the view: incoming responses will be discarded.
    pub fn close(&mut self) {
        self.open = None;
        self.reveal = false;
    }

    /// The row of the open file is to be brought into view in its list.
    pub fn reveal(&mut self) {
        self.reveal = self.open.is_some();
    }

    /// The file whose row the list brings into view in this frame.
    pub fn revealed(&self) -> Option<&DiffTarget> {
        self.target().filter(|_| self.reveal)
    }

    /// The frame that scrolled the list is drawn.
    pub fn take_reveal(&mut self) {
        self.reveal = false;
    }

    pub fn target(&self) -> Option<&DiffTarget> {
        self.open.as_ref().map(|o| &o.target)
    }

    /// The response to request `seq`, as the document built from it off the UI thread
    /// ([`Tab::request_diff`]). Kept only if it is the one of the open diff: returns `false` if
    /// it was discarded.
    pub fn receive(&mut self, seq: u64, result: Result<DiffDoc, String>) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        if open.seq != seq || (open.answer.is_some() && !open.reloading) {
            return false;
        }
        open.reloading = false;
        // The same diff again: document, selection and scroll stay as they are.
        if let (Some(Ok(doc)), Ok(new)) = (&open.answer, &result)
            && doc.diff == new.diff
            && (doc.options, doc.partial) == (new.options, new.partial)
        {
            return true;
        }
        open.answer = Some(result);
        open.selection.clear();
        true
    }

    /// Shows the loaded diff as a file stored in Git LFS (`lfs`) or not (S63): the document is
    /// rebuilt only if that changes, and then its selection is cleared.
    pub fn set_lfs(&mut self, lfs: bool) {
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(Ok(doc)) = &mut open.answer else {
            return;
        };
        if doc.lfs == lfs {
            return;
        }
        let built = std::mem::replace(doc, DiffDoc::new(Diff::default(), &open.target.path));
        *doc = built.with_lfs(&open.target.path, lfs);
        open.selection.clear();
    }

    /// The selected lines of the open diff (empty if there is none).
    pub fn selection(&self) -> Option<&LineSelection> {
        self.open.as_ref().map(|o| &o.selection)
    }

    /// The loaded diff with its selection, to modify.
    pub fn loaded_mut(&mut self) -> Option<(&DiffTarget, &DiffDoc, &mut LineSelection)> {
        let open = self.open.as_mut()?;
        match &open.answer {
            Some(Ok(doc)) => Some((&open.target, doc, &mut open.selection)),
            _ => None,
        }
    }

    /// The loaded diff with its selection.
    pub fn loaded(&self) -> Option<(&DiffTarget, &DiffDoc, &LineSelection)> {
        let open = self.open.as_ref()?;
        match &open.answer {
            Some(Ok(doc)) => Some((&open.target, doc, &open.selection)),
            _ => None,
        }
    }

    pub fn pane(&self) -> Pane<'_> {
        match &self.open {
            None => Pane::Closed,
            Some(Open { target, answer, .. }) => match answer {
                None => Pane::Loading(target),
                Some(Ok(doc)) => Pane::Loaded(target, doc),
                Some(Err(e)) => Pane::Failed(target, e),
            },
        }
    }
}

/// A view row: indices into the document's [`Diff`], so thousands of rows do not
/// copy the content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Title of the file `files[f]`.
    File(usize),
    /// Information under the title (modes, binary, empty file...).
    Note(usize, String),
    /// Header of the hunk `files[f].hunks[h]`.
    Hunk(usize, usize),
    /// Row `files[f].hunks[h].lines[l]`.
    Line(usize, usize, usize),
    /// `\ No newline at end of file` after the previous row.
    NoNewline,
    /// Space between one file and the next.
    Gap,
}

/// A diff ready to draw: the rows in order, the column widths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffDoc {
    pub diff: Diff,
    pub rows: Vec<Row>,
    /// Digits of the line number columns.
    pub number_width: usize,
    /// Text columns of the widest row (after tabs and any cut).
    pub max_cols: usize,
    /// Lines added and removed in each file.
    counts: Vec<(usize, usize)>,
    /// The removed line and the added line that takes its place, each by `(file, hunk, line)`
    /// with the line of the other (see [`word_diff::pairs`]).
    pairs: HashMap<LineKey, usize>,
    /// The changed parts of the paired lines asked for so far (see [`DiffDoc::emphasis`]).
    emphasis: EmphasisCache,
    /// The code colours of each file (S67), filled off the UI thread: one part per hunk, its
    /// old lines and its new lines coloured each on their own (see [`DiffDoc::code`]).
    colours: Vec<Colours>,
    /// The rows of the side by side view.
    pub split: Vec<SplitRow>,
    /// The file is stored in Git LFS (S63): the rows show "Stored in Git LFS (`<size>`)" in place
    /// of the pointer text, and no hunks or lines (see [`DiffDoc::with_lfs`]).
    pub lfs: bool,
    /// The options the engine read the diff with (the `options` of the answer): what the header
    /// marks, and the context the line commands are sent with.
    pub options: DiffOptions,
    /// The engine allows staging, unstaging and discarding lines of this diff: `false` for one
    /// read with whitespace ignored (`"partial": false` in the answer), whose lines do not
    /// describe the real change.
    pub partial: bool,
}

/// A line of the document: `(file, hunk, line)`.
type LineKey = (usize, usize, usize);

/// Columns to highlight in a line.
pub type Columns = Arc<[Range<usize>]>;

/// The changed parts of the paired lines compared so far; `None`: too different to highlight.
/// Not part of what a document is: two documents are equal whatever was asked of them.
#[derive(Debug, Clone, Default)]
struct EmphasisCache(RefCell<HashMap<LineKey, Option<Columns>>>);

impl PartialEq for EmphasisCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for EmphasisCache {}

/// A row of the side by side view: the old file on the left, the new on the right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitRow {
    File(usize),
    Note(usize, String),
    Hunk(usize, usize),
    /// Lines `l` of hunk `h` of file `f`: removed or context on the left, added or context on
    /// the right; a side is empty where the other has more lines.
    Lines(usize, usize, Option<usize>, Option<usize>),
    Gap,
}

impl DiffDoc {
    /// `diff` is the response of `diff.commit` for `path`: the engine also returns the files
    /// that have `path` as source (e.g. a copy from `path`); the ones that arrive at
    /// `path` are kept (two for a type change), or all of them if none arrives there.
    pub fn new(diff: Diff, path: &RepoPath) -> Self {
        Self::build(diff, path, false)
    }

    /// The same document for a file stored in Git LFS (`lfs`) or not: what git diffs of an LFS
    /// file is its pointer, so each file gets the note with the size from the pointer instead
    /// of its hunks (there are no lines to select).
    pub fn with_lfs(self, path: &RepoPath, lfs: bool) -> Self {
        if self.lfs == lfs {
            return self;
        }
        let (options, partial) = (self.options, self.partial);
        Self::build(self.diff, path, lfs).with_options(options, partial)
    }

    /// The same document, read by the engine with `options`; `partial`: its lines can be
    /// staged, unstaged and discarded ([`DiffDoc::partial`]).
    #[must_use]
    pub fn with_options(mut self, options: DiffOptions, partial: bool) -> Self {
        self.options = options;
        self.partial = partial;
        self
    }

    /// Whitespace differences are not in this diff: the header says so.
    pub fn whitespace_ignored(&self) -> bool {
        !self.options.partial()
    }

    fn build(mut diff: Diff, path: &RepoPath, lfs: bool) -> Self {
        if diff.files.iter().any(|f| f.new_path == *path) {
            diff.files.retain(|f| f.new_path == *path);
        }
        let mut rows = Vec::new();
        let mut max_number = 0;
        let mut max_cols = 0;
        let mut pairs = HashMap::new();
        let mut colours = Vec::with_capacity(diff.files.len());
        for (f, file) in diff.files.iter().enumerate() {
            if f > 0 {
                rows.push(Row::Gap);
            }
            rows.push(Row::File(f));
            rows.extend(file_notes(file).into_iter().map(|n| Row::Note(f, n)));
            if lfs {
                rows.push(Row::Note(f, crate::lfs::note(file)));
                colours.push(Colours::default());
                continue;
            }
            colours.push(file_colours(file));
            for (h, hunk) in file.hunks.iter().enumerate() {
                let kinds: Vec<LineKind> = hunk.lines.iter().map(|l| l.kind).collect();
                for (old, new) in word_diff::pairs(&kinds) {
                    pairs.insert((f, h, old), new);
                    pairs.insert((f, h, new), old);
                }
                rows.push(Row::Hunk(f, h));
                max_number = max_number
                    .max(hunk.old_start + hunk.old_count)
                    .max(hunk.new_start + hunk.new_count);
                for (l, line) in hunk.lines.iter().enumerate() {
                    rows.push(Row::Line(f, h, l));
                    let text = display_line(&line.content.to_string_lossy());
                    max_cols = max_cols.max(text.cols);
                    if line.no_newline {
                        rows.push(Row::NoNewline);
                    }
                }
            }
        }
        let split = split_rows(&diff, &rows);
        let counts = diff.files.iter().map(FileDiff::line_counts).collect();
        Self {
            diff,
            rows,
            number_width: number_width(max_number),
            max_cols,
            counts,
            pairs,
            emphasis: EmphasisCache::default(),
            colours,
            split,
            lfs,
            options: DiffOptions::default(),
            partial: true,
        }
    }

    /// The changed parts of line `l` of hunk `h` of file `f`, in columns, if it is a removed
    /// line or the added line that takes its place and the two are alike enough (see
    /// [`word_diff`]).
    ///
    /// Compared the first time a line is asked for, so only the lines that get drawn: comparing
    /// every pair of a large diff of long lines takes seconds.
    pub fn emphasis(&self, f: usize, h: usize, l: usize) -> Option<Columns> {
        let other = *self.pairs.get(&(f, h, l))?;
        let mut cache = self.emphasis.0.borrow_mut();
        if let Some(known) = cache.get(&(f, h, l)) {
            return known.clone();
        }
        let lines = &self.diff.files.get(f)?.hunks.get(h)?.lines;
        let (old, new) = match lines.get(l)?.kind {
            LineKind::Removed => (l, other),
            _ => (other, l),
        };
        let a = lines[old].content.to_string_lossy();
        let b = lines.get(new)?.content.to_string_lossy();
        let (in_old, in_new) = match word_diff::changed(&a, &b) {
            Some((in_old, in_new)) => (
                Some(Columns::from(columns(&a, &in_old))),
                Some(Columns::from(columns(&b, &in_new))),
            ),
            None => (None, None),
        };
        cache.insert((f, h, old), in_old);
        cache.insert((f, h, new), in_new);
        cache.get(&(f, h, l)).cloned().flatten()
    }

    /// The code colours of line `l` of hunk `h` of file `f`, once its file has been coloured
    /// (S67); `None`: plain.
    pub(crate) fn code(&self, f: usize, h: usize, l: usize) -> Option<&[Span]> {
        self.colours.get(f)?.line(h, l)
    }

    /// The colours of the files, whose jobs the tab starts.
    pub(crate) fn colours(&self) -> &[Colours] {
        &self.colours
    }

    /// Lines added and removed in file `f`.
    pub fn file_counts(&self, f: usize) -> (usize, usize) {
        self.counts.get(f).copied().unwrap_or_default()
    }

    /// Lines added and removed in all files (none for an LFS file: they are pointer lines).
    pub fn line_counts(&self) -> (usize, usize) {
        if self.lfs {
            return (0, 0);
        }
        self.counts
            .iter()
            .fold((0, 0), |(a, d), (fa, fd)| (a + fa, d + fd))
    }
}

/// The lines of `file` to colour: in each hunk the old lines (context and removed) and the new
/// ones (context and added), each side from a fresh state; a context line keeps the colours of
/// the new side.
fn file_colours(file: &FileDiff) -> Colours {
    let mut parts = Vec::with_capacity(file.hunks.len());
    let mut sequences = Vec::with_capacity(2 * file.hunks.len());
    for (h, hunk) in file.hunks.iter().enumerate() {
        parts.push(hunk.lines.len());
        // `keep`: the kind of the side; its context lines are kept only on the new side.
        let side = |keep: LineKind| syntax::Sequence {
            part: h,
            lines: hunk
                .lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.kind == keep || line.kind == LineKind::Context)
                .map(|(l, line)| {
                    let to = (line.kind == keep || keep == LineKind::Added).then_some(l);
                    (to, line.content.to_string_lossy().into_owned())
                })
                .collect(),
        };
        sequences.push(side(LineKind::Removed));
        sequences.push(side(LineKind::Added));
    }
    Colours::new(&file.path().to_string_lossy(), &parts, sequences)
}

/// The side by side rows: the unified rows, with each run of removed lines next to the run of
/// added lines after it.
fn split_rows(diff: &Diff, rows: &[Row]) -> Vec<SplitRow> {
    let mut out = Vec::new();
    for row in rows {
        match row {
            Row::File(f) => out.push(SplitRow::File(*f)),
            Row::Note(f, note) => out.push(SplitRow::Note(*f, note.clone())),
            Row::Gap => out.push(SplitRow::Gap),
            Row::Hunk(f, h) => {
                out.push(SplitRow::Hunk(*f, *h));
                let lines = &diff.files[*f].hunks[*h].lines;
                let mut l = 0;
                while l < lines.len() {
                    if lines[l].kind == LineKind::Context {
                        out.push(SplitRow::Lines(*f, *h, Some(l), Some(l)));
                        l += 1;
                        continue;
                    }
                    let removed: Vec<usize> = (l..lines.len())
                        .take_while(|&i| lines[i].kind == LineKind::Removed)
                        .collect();
                    let after = l + removed.len();
                    let added: Vec<usize> = (after..lines.len())
                        .take_while(|&i| lines[i].kind == LineKind::Added)
                        .collect();
                    for k in 0..removed.len().max(added.len()) {
                        out.push(SplitRow::Lines(
                            *f,
                            *h,
                            removed.get(k).copied(),
                            added.get(k).copied(),
                        ));
                    }
                    l = after + added.len();
                }
            }
            Row::Line(..) | Row::NoNewline => {}
        }
    }
    out
}

/// File title: the path, or `old -> new` for renames and copies (ASCII: the default fonts
/// have no arrows).
pub fn file_title(file: &FileDiff) -> String {
    match file.change {
        Change::Renamed | Change::Copied if file.old_path != file.new_path => format!(
            "{} -> {}",
            file.old_path.to_string_lossy(),
            file.new_path.to_string_lossy()
        ),
        _ => file.path().to_string_lossy().into_owned(),
    }
}

/// Kind of change, similarity and changed lines (`counts`: added and removed), e.g.
/// `renamed 92%  +1 -1`.
pub fn file_summary(file: &FileDiff, counts: (usize, usize)) -> String {
    let mut summary = file_kind(file);
    let (added, removed) = counts;
    if added + removed > 0 {
        summary.push_str(&format!("  +{added} -{removed}"));
    }
    summary
}

/// Kind of change and similarity, e.g. `renamed  92%`.
pub fn file_kind(file: &FileDiff) -> String {
    let mut parts = vec![change_name(file.change)];
    if let Some(similarity) = file.similarity {
        parts.push(format!("{similarity}%"));
    }
    if file.is_submodule() {
        parts.push(tr!("diff-submodule-badge"));
    }
    parts.join("  ")
}

/// The information rows under the title: changed modes and, if the file has no hunks, why.
pub fn file_notes(file: &FileDiff) -> Vec<String> {
    let mut notes = Vec::new();
    match (file.old_mode, file.new_mode) {
        (Some(old), Some(new)) if old != new => notes.push(tr!(
            "diff-note-mode",
            old = format!("{old:o}"),
            new = format!("{new:o}")
        )),
        (None, Some(new)) if file.change == Change::Added => {
            notes.push(tr!("diff-note-new-file", mode = format!("{new:o}")));
        }
        (Some(old), None) if file.change == Change::Deleted => {
            notes.push(tr!("diff-note-deleted-file", mode = format!("{old:o}")));
        }
        _ => {}
    }
    if file.is_submodule() {
        notes.push(tr!("diff-note-submodule"));
    }
    if !file.hunks.is_empty() {
        return notes;
    }
    let reason = if file.change == Change::Unmerged {
        tr!("diff-reason-unmerged")
    } else if file.binary {
        tr!("diff-reason-binary")
    } else {
        match file.change {
            Change::Renamed => tr!("diff-reason-exact-rename"),
            Change::Copied => tr!("diff-reason-exact-copy"),
            Change::Added => tr!("diff-reason-empty-file"),
            Change::Deleted => tr!("diff-reason-empty-file-deleted"),
            _ if file.old_mode != file.new_mode => tr!("diff-reason-mode-only"),
            _ => tr!("diff-reason-no-change"),
        }
    };
    notes.push(reason);
    notes
}

/// Spaces in a tab.
pub const TAB_WIDTH: usize = 4;
/// Columns shown at most per row: beyond that the row is cut and says so.
pub const MAX_LINE_COLS: usize = 1000;

/// The content of a row as it is to be drawn.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisplayLine {
    /// Pieces of text; `true` for the marks put in place of control characters (`^M` for
    /// `\r`), to be drawn dimmer.
    pub spans: Vec<(String, bool)>,
    /// Columns taken (one character, one column).
    pub cols: usize,
    /// Characters cut at the end because the row exceeds [`MAX_LINE_COLS`].
    pub cut: usize,
}

/// Makes a row readable: tabs expanded to the next multiple of [`TAB_WIDTH`], `\r` and
/// the other control characters as `^M`, `^[`...; beyond [`MAX_LINE_COLS`] columns the
/// row is cut.
pub fn display_line(content: &str) -> DisplayLine {
    let mut out = DisplayLine::default();
    let push = |out: &mut DisplayLine, text: &str, special: bool| match out.spans.last_mut() {
        Some((last, s)) if *s == special => last.push_str(text),
        _ => out.spans.push((text.to_owned(), special)),
    };
    let mut chars = content.chars();
    while let Some(c) = chars.next() {
        if out.cols >= MAX_LINE_COLS {
            out.cut = 1 + chars.count();
            break;
        }
        match c {
            '\t' => {
                let n = TAB_WIDTH - out.cols % TAB_WIDTH;
                push(&mut out, &" ".repeat(n), false);
                out.cols += n;
            }
            c if c.is_ascii_control() => {
                let shown = char::from((c as u8) ^ 0x40);
                push(&mut out, &format!("^{shown}"), true);
                out.cols += 2;
            }
            c => {
                let mut buf = [0; 4];
                push(&mut out, c.encode_utf8(&mut buf), false);
                out.cols += 1;
            }
        }
    }
    out
}

/// The char ranges `ranges` of `content` as the columns [`display_line`] puts them in (tabs
/// expanded, control characters two columns wide, nothing past the cut).
pub fn columns(content: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut starts = Vec::with_capacity(content.len() + 1);
    let mut cols = 0;
    for c in content.chars() {
        starts.push(cols);
        cols += match c {
            '\t' => TAB_WIDTH - cols % TAB_WIDTH,
            c if c.is_ascii_control() => 2,
            _ => 1,
        };
    }
    starts.push(cols);
    ranges
        .iter()
        .filter_map(|r| {
            let start = *starts.get(r.start)?;
            let end = (*starts.get(r.end)?).min(MAX_LINE_COLS);
            (start < end).then_some(start..end)
        })
        .collect()
}

/// Digits needed to write `max` (at least 1).
pub fn number_width(max: u32) -> usize {
    max.max(1).ilog10() as usize + 1
}

/// Line number right-aligned to `width` digits, or spaces if the row does not exist on that side.
pub fn line_number(number: Option<u32>, width: usize) -> String {
    match number {
        Some(n) => format!("{n:>width$}"),
        None => " ".repeat(width),
    }
}

/// The sign of the row as git writes it: ` `, `+`, `-`.
pub fn line_prefix(kind: LineKind) -> char {
    char::from(kind.prefix())
}

impl Tab {
    /// The actions of this area, dispatched by [`Tab::apply`].
    pub(crate) fn apply_diff(&mut self, action: Action) {
        let walk = matches!(action, Action::Walk(_));
        match action {
            Action::Open(target) | Action::Walk(target) => {
                if let Some(repo) = &mut self.repo {
                    repo.conflict.close();
                    repo.file.close();
                }
                if let Some(seq) = self.repo.as_mut().and_then(|r| r.diff.open(target.clone())) {
                    self.request_diff(&target, seq);
                }
                if walk && let Some(repo) = &mut self.repo {
                    repo.diff.reveal();
                }
            }
            Action::Close => {
                if let Some(repo) = &mut self.repo {
                    repo.diff.close();
                }
            }
            Action::Retry => {
                let repo = self.repo.as_mut();
                if let Some((seq, target)) = repo.and_then(|r| {
                    let seq = r.diff.retry()?;
                    Some((seq, r.diff.target()?.clone()))
                }) {
                    self.request_diff(&target, seq);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_domain::{ByteText, Hunk, Line};

    fn oid(n: u8) -> Oid {
        Oid::from_bytes([n; 20])
    }

    fn target(n: u8, path: &str) -> DiffTarget {
        DiffTarget {
            source: DiffSource::Commit(oid(n)),
            path: path.into(),
        }
    }

    fn line(kind: LineKind, old: Option<u32>, new: Option<u32>, text: &str) -> Line {
        Line {
            kind,
            old_line: old,
            new_line: new,
            content: ByteText::from(text),
            no_newline: false,
        }
    }

    fn file(change: Change, old: &str, new: &str, hunks: Vec<Hunk>) -> FileDiff {
        FileDiff {
            old_path: old.into(),
            new_path: new.into(),
            change,
            similarity: None,
            old_mode: Some(0o100644),
            new_mode: Some(0o100644),
            old_oid: Some(oid(1)),
            new_oid: Some(oid(2)),
            binary: false,
            hunks,
        }
    }

    fn hunk() -> Hunk {
        let mut last = line(LineKind::Added, None, Some(10), "end");
        last.no_newline = true;
        Hunk {
            old_start: 8,
            old_count: 2,
            new_start: 8,
            new_count: 3,
            section: ByteText::from("fn main() {"),
            lines: vec![
                line(LineKind::Context, Some(8), Some(8), "a"),
                line(LineKind::Removed, Some(9), None, "b\tc"),
                line(LineKind::Added, None, Some(9), "B"),
                last,
            ],
        }
    }

    fn diff(files: Vec<FileDiff>) -> Diff {
        Diff { files }
    }

    /// The response `result` to request `seq`, with the document built for the open file.
    fn receive(state: &mut DiffState, seq: u64, result: Result<Diff, String>) -> bool {
        let path = state.target().map(|t| t.path.clone()).unwrap_or_default();
        state.receive(seq, result.map(|diff| DiffDoc::new(diff, &path)))
    }

    #[test]
    fn opening_asks_once_and_keeps_the_answer() {
        let mut s = DiffState::default();
        assert_eq!(s.pane(), Pane::Closed);
        let seq = s.open(target(1, "a.rs")).expect("first request");
        assert_eq!(s.open(target(1, "a.rs")), None);
        assert_eq!(s.pane(), Pane::Loading(&target(1, "a.rs")));
        assert!(receive(
            &mut s,
            seq,
            Ok(diff(vec![file(
                Change::Modified,
                "a.rs",
                "a.rs",
                vec![hunk()]
            )]))
        ));
        assert!(matches!(s.pane(), Pane::Loaded(t, _) if *t == target(1, "a.rs")));
        // A second response with the same number does not replace the first.
        assert!(!receive(&mut s, seq, Err("late".to_owned())));
        assert_eq!(s.open(target(1, "a.rs")), None);
    }

    #[test]
    fn answers_for_another_file_or_after_closing_are_dropped() {
        let mut s = DiffState::default();
        let first = s.open(target(1, "a.rs")).unwrap();
        let second = s.open(target(1, "b.rs")).unwrap();
        assert_ne!(first, second);
        assert!(!receive(&mut s, first, Ok(diff(Vec::new()))));
        assert_eq!(s.pane(), Pane::Loading(&target(1, "b.rs")));
        // Same path, different commit: it is another diff.
        let third = s.open(target(2, "b.rs")).unwrap();
        assert!(!receive(&mut s, second, Ok(diff(Vec::new()))));
        s.close();
        assert!(!receive(&mut s, third, Ok(diff(Vec::new()))));
        assert_eq!(s.pane(), Pane::Closed);
        assert_eq!(s.target(), None);
    }

    #[test]
    fn errors_are_shown_and_can_be_retried() {
        let mut s = DiffState::default();
        let seq = s.open(target(1, "a.rs")).unwrap();
        assert_eq!(s.retry(), None, "nothing to retry while loading");
        assert!(receive(&mut s, seq, Err("unknown commit".to_owned())));
        assert_eq!(s.pane(), Pane::Failed(&target(1, "a.rs"), "unknown commit"));
        let again = s.retry().expect("new request");
        assert_ne!(again, seq);
        assert_eq!(s.pane(), Pane::Loading(&target(1, "a.rs")));
        // Reopening the same file after an error also requests it.
        assert!(receive(&mut s, again, Err("again".to_owned())));
        assert!(s.open(target(1, "a.rs")).is_some());
    }

    #[test]
    fn rows_follow_files_hunks_and_lines() {
        let doc = DiffDoc::new(
            diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk()])]),
            &"a.rs".into(),
        );
        assert_eq!(
            doc.rows,
            vec![
                Row::File(0),
                Row::Hunk(0, 0),
                Row::Line(0, 0, 0),
                Row::Line(0, 0, 1),
                Row::Line(0, 0, 2),
                Row::Line(0, 0, 3),
                Row::NoNewline,
            ]
        );
        assert_eq!(doc.number_width, 2, "up to line 11");
        // `b\tc`: the tab brings `c` to column 4.
        assert_eq!(doc.max_cols, 5);
        assert_eq!(doc.line_counts(), (2, 1));
        let header = String::from_utf8(doc.diff.files[0].hunks[0].header()).unwrap();
        assert_eq!(header, "@@ -8,2 +8,3 @@ fn main() {");
    }

    #[test]
    fn only_files_that_end_at_the_path_are_kept() {
        // The engine also returns the copy that starts from `a.rs`.
        let copy = file(Change::Copied, "a.rs", "b.rs", vec![hunk()]);
        let modified = file(Change::Modified, "a.rs", "a.rs", vec![hunk()]);
        let doc = DiffDoc::new(diff(vec![modified.clone(), copy]), &"a.rs".into());
        assert_eq!(doc.diff.files, vec![modified]);
        // A type change: two files on the same path, kept separate.
        let deleted = file(Change::Deleted, "l", "l", Vec::new());
        let added = file(Change::Added, "l", "l", Vec::new());
        let doc = DiffDoc::new(diff(vec![deleted, added]), &"l".into());
        assert_eq!(doc.diff.files.len(), 2);
        assert!(doc.rows.contains(&Row::Gap));
        assert_eq!(doc.number_width, 1);
    }

    #[test]
    fn titles_and_notes() {
        let mut renamed = file(
            Change::Renamed,
            "src/main.rs",
            "src/bin/app.rs",
            vec![hunk()],
        );
        renamed.similarity = Some(92);
        assert_eq!(file_title(&renamed), "src/main.rs -> src/bin/app.rs");
        assert_eq!(
            file_summary(&renamed, renamed.line_counts()),
            "renamed  92%  +2 -1"
        );
        assert_eq!(file_kind(&renamed), "renamed  92%");
        assert!(file_notes(&renamed).is_empty());

        renamed.hunks.clear();
        renamed.old_mode = None;
        renamed.new_mode = None;
        assert_eq!(file_notes(&renamed), ["exact rename: content unchanged"]);

        let mut mode = file(Change::Modified, "run.sh", "run.sh", Vec::new());
        mode.new_mode = Some(0o100755);
        assert_eq!(file_title(&mode), "run.sh");
        assert_eq!(
            file_notes(&mode),
            [
                "mode 100644 -> 100755",
                "mode change only: content unchanged"
            ]
        );

        let mut empty = file(Change::Deleted, ".gitkeep", ".gitkeep", Vec::new());
        empty.new_mode = None;
        assert_eq!(
            file_notes(&empty),
            ["deleted file, mode 100644", "empty file deleted"]
        );

        let mut binary = file(Change::Added, "logo.png", "logo.png", Vec::new());
        binary.old_mode = None;
        binary.binary = true;
        assert_eq!(
            file_notes(&binary),
            [
                "new file, mode 100644",
                "binary file: the content is not shown"
            ]
        );

        let mut sub = file(Change::Modified, "vendor/lib", "vendor/lib", vec![hunk()]);
        sub.old_mode = Some(0o160000);
        sub.new_mode = Some(0o160000);
        assert!(file_summary(&sub, sub.line_counts()).contains("[submodule]"));
        assert_eq!(file_notes(&sub).len(), 1);

        let mut conflict = file(Change::Unmerged, "x", "x", Vec::new());
        conflict.old_mode = None;
        conflict.new_mode = None;
        assert!(file_notes(&conflict)[0].starts_with("unmerged file"));
    }

    #[test]
    fn tabs_and_control_characters_are_readable() {
        let plain = display_line("let x = 1;");
        assert_eq!(plain.spans, [("let x = 1;".to_owned(), false)]);
        assert_eq!((plain.cols, plain.cut), (10, 0));

        // Tab up to the next multiple of 4, from the column where it is.
        assert_eq!(display_line("\tx").spans, [("    x".to_owned(), false)]);
        assert_eq!(display_line("ab\tx").spans, [("ab  x".to_owned(), false)]);
        assert_eq!(display_line("abcd\tx").cols, 9);

        // The `\r` of a CRLF row and the other control characters are visible.
        let crlf = display_line("end\r");
        assert_eq!(
            crlf.spans,
            [("end".to_owned(), false), ("^M".to_owned(), true)]
        );
        assert_eq!(crlf.cols, 5);
        assert_eq!(display_line("\u{1b}[0m").spans[0], ("^[".to_owned(), true));

        // Non-ASCII characters: one column each.
        assert_eq!(display_line("naïve").cols, 5);
        // Non-UTF-8 content: the replacement character.
        let lossy = ByteText::from_bytes(b"a\xffb".to_vec());
        assert_eq!(
            display_line(&lossy.to_string_lossy()).spans[0].0,
            "a\u{fffd}b"
        );
    }

    #[test]
    fn long_lines_are_cut() {
        let long = "x".repeat(MAX_LINE_COLS + 25);
        let shown = display_line(&long);
        assert_eq!(shown.cols, MAX_LINE_COLS);
        assert_eq!(shown.cut, 25);
        assert_eq!(display_line(&"y".repeat(MAX_LINE_COLS)).cut, 0);
    }

    #[test]
    fn line_numbers() {
        assert_eq!(number_width(0), 1);
        assert_eq!(number_width(9), 1);
        assert_eq!(number_width(10), 2);
        assert_eq!(number_width(12_345), 5);
        assert_eq!(line_number(Some(7), 3), "  7");
        assert_eq!(line_number(None, 3), "   ");
        assert_eq!(line_number(Some(1234), 3), "1234");
        assert_eq!(line_prefix(LineKind::Added), '+');
        assert_eq!(line_prefix(LineKind::Removed), '-');
        assert_eq!(line_prefix(LineKind::Context), ' ');
    }

    #[test]
    fn reload_asks_again_for_the_same_file() {
        let mut state = DiffState::default();
        assert_eq!(state.reload(), None, "nothing to reload");
        let first = state.open(target(1, "a")).unwrap();
        assert!(receive(&mut state, first, Ok(Diff { files: Vec::new() })));
        let second = state.reload().unwrap();
        assert_ne!(first, second);
        assert!(
            matches!(state.pane(), Pane::Loaded(..)),
            "the old diff stays"
        );
        assert!(state.is_reloading());
        // The response of the old request no longer counts.
        assert!(!receive(&mut state, first, Ok(Diff { files: Vec::new() })));
        assert!(receive(&mut state, second, Ok(Diff { files: Vec::new() })));
        assert!(matches!(state.pane(), Pane::Loaded(..)));
        assert!(!state.is_reloading());
    }

    #[test]
    fn reload_after_an_error_shows_the_loading_state() {
        let mut state = DiffState::default();
        let first = state.open(target(1, "a")).unwrap();
        assert!(receive(&mut state, first, Err("boom".into())));
        state.reload().unwrap();
        assert!(matches!(state.pane(), Pane::Loading(_)));
        assert!(!state.is_reloading());
    }

    #[test]
    fn a_new_answer_clears_the_line_selection() {
        let mut state = DiffState::default();
        assert!(state.loaded().is_none());
        let seq = state.open(target(1, "a.rs")).unwrap();
        assert!(
            state.loaded_mut().is_none(),
            "nothing to select while loading"
        );
        let one = || diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk()])]);
        assert!(receive(&mut state, seq, Ok(one())));
        let (_, doc, selection) = state.loaded_mut().unwrap();
        let doc = doc.clone();
        selection.click(&doc, 3, false);
        assert_eq!(state.selection().map(LineSelection::len), Some(1));
        let again = state.reload().unwrap();
        assert_eq!(
            state.selection().map(LineSelection::len),
            Some(1),
            "reload: the selection stays while the old diff is shown"
        );
        assert!(receive(&mut state, again, Ok(one())));
        assert_eq!(
            state.selection().map(LineSelection::len),
            Some(1),
            "same diff: selection kept"
        );
        let changed = state.reload().unwrap();
        let two = diff(vec![file(Change::Added, "a.rs", "a.rs", vec![hunk()])]);
        assert!(receive(&mut state, changed, Ok(two)));
        assert!(
            state.selection().unwrap().is_empty(),
            "different diff: selection cleared"
        );
        let (_, doc, selection) = state.loaded_mut().unwrap();
        let doc = doc.clone();
        selection.click(&doc, 3, false);
        // Another file: new selection.
        state.open(target(1, "b.rs")).unwrap();
        assert!(state.selection().unwrap().is_empty());
    }

    #[test]
    fn each_source_asks_its_command_with_the_options() {
        use project_engine::DiffWhitespace;
        let path = RepoPath::from("src/lib.rs");
        let commit = DiffTarget::commit(oid(3), path.clone());
        let (command, params) = commit.request(DiffOptions::default());
        assert_eq!(command, "diff.commit");
        assert_eq!(
            params,
            serde_json::json!({
                "id": oid(3).to_string(),
                "path": "src/lib.rs",
                "whitespace": "show",
                "context": 3,
            })
        );
        let range = DiffTarget {
            source: DiffSource::Range {
                from: oid(1),
                to: oid(2),
                merge_base: true,
            },
            path: path.clone(),
        };
        let all = DiffOptions {
            whitespace: DiffWhitespace::IgnoreAll,
            context: DiffOptions::MAX_CONTEXT,
        };
        let (command, params) = range.request(all);
        assert_eq!(command, "diff.range");
        assert_eq!(
            params,
            serde_json::json!({
                "from": oid(1).to_string(),
                "to": oid(2).to_string(),
                "merge_base": true,
                "path": "src/lib.rs",
                "whitespace": "ignore_all",
                "context": 100_000,
            })
        );
        let change = DiffOptions {
            whitespace: DiffWhitespace::IgnoreChange,
            context: 10,
        };
        for (source, expected) in [
            (DiffSource::Worktree, "diff.worktree"),
            (DiffSource::Index, "diff.index"),
        ] {
            let target = DiffTarget {
                source,
                path: path.clone(),
            };
            let (command, params) = target.request(change);
            assert_eq!(command, expected);
            assert_eq!(
                params,
                serde_json::json!({
                    "path": "src/lib.rs",
                    "whitespace": "ignore_change",
                    "context": 10,
                })
            );
        }
    }

    /// The answer of the engine says what the diff was read with: the document keeps it, and a
    /// diff read with whitespace ignored (`"partial": false`, no digest) is not one whose lines
    /// can be written, whatever the options say.
    #[test]
    fn the_answer_carries_its_options_into_the_document() {
        use project_engine::DiffWhitespace;
        let file =
            serde_json::to_value(file(Change::Modified, "a.rs", "a.rs", vec![hunk()])).unwrap();
        let mut with_digest = file.clone();
        with_digest["digest"] = "0123".into();
        let shown: DiffAnswer = serde_json::from_value(serde_json::json!({
            "files": [with_digest],
            "options": { "whitespace": "show", "context": 25 },
        }))
        .unwrap();
        let doc = shown.into_doc(&"a.rs".into());
        assert_eq!(doc.options, DiffOptions::with_context(25));
        assert!(doc.partial && !doc.whitespace_ignored());
        assert_eq!(doc.diff.files.len(), 1);

        let ignored: DiffAnswer = serde_json::from_value(serde_json::json!({
            "files": [file],
            "options": { "whitespace": "ignore_all", "context": 3 },
            "partial": false,
        }))
        .unwrap();
        let doc = ignored.into_doc(&"a.rs".into());
        assert_eq!(doc.options.whitespace, DiffWhitespace::IgnoreAll);
        assert!(!doc.partial && doc.whitespace_ignored());
        // The LFS view of the same document keeps them.
        let lfs = doc.with_lfs(&"a.rs".into(), true);
        assert!(lfs.lfs && !lfs.partial && lfs.whitespace_ignored());

        // `partial: false` alone is enough, and so are the options alone.
        for answer in [
            serde_json::json!({
                "files": [file],
                "options": { "whitespace": "show", "context": 3 },
                "partial": false,
            }),
            serde_json::json!({
                "files": [file],
                "options": { "whitespace": "ignore_change", "context": 3 },
            }),
        ] {
            let answer: DiffAnswer = serde_json::from_value(answer).unwrap();
            assert!(!answer.into_doc(&"a.rs".into()).partial);
        }
    }

    /// The same lines read with other options are another document: a reload that changes
    /// only the options replaces the one on screen (and clears its selection).
    #[test]
    fn a_reload_with_other_options_replaces_an_equal_diff() {
        let mut state = DiffState::default();
        let seq = state.open(target(1, "a.rs")).unwrap();
        let one = || diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk()])]);
        let doc = |options, partial| {
            Ok(DiffDoc::new(one(), &"a.rs".into()).with_options(options, partial))
        };
        assert!(state.receive(seq, doc(DiffOptions::default(), true)));
        let (_, loaded, selection) = state.loaded_mut().unwrap();
        let loaded = loaded.clone();
        selection.click(&loaded, 3, false);
        assert_eq!(state.selection().unwrap().len(), 1);

        let same = state.reload().unwrap();
        assert!(state.is_reloading());
        assert!(state.receive(same, doc(DiffOptions::default(), true)));
        assert_eq!(state.selection().unwrap().len(), 1, "same diff: kept");

        let wider = state.reload().unwrap();
        assert!(state.receive(wider, doc(DiffOptions::with_context(10), true)));
        let (_, loaded, selection) = state.loaded().unwrap();
        assert_eq!(loaded.options.context, 10);
        assert!(selection.is_empty(), "other options: selection cleared");
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the expected ranges, not a range of values"
    )]
    fn char_ranges_become_display_columns() {
        // The tab takes the columns up to 4, the control character two.
        assert_eq!(columns("a\tb", &[2..3]), vec![4..5]);
        assert_eq!(columns("\u{1b}x", &[1..2]), vec![2..3]);
        assert_eq!(columns("abc", &[0..1, 3..9]), [0..1]);
    }

    #[test]
    fn split_rows_put_removed_lines_next_to_the_added_ones() {
        // a | b\tc -> B | end (added, no newline)
        let doc = DiffDoc::new(
            diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk()])]),
            &"a.rs".into(),
        );
        assert_eq!(
            doc.split,
            [
                SplitRow::File(0),
                SplitRow::Hunk(0, 0),
                SplitRow::Lines(0, 0, Some(0), Some(0)),
                SplitRow::Lines(0, 0, Some(1), Some(2)),
                SplitRow::Lines(0, 0, None, Some(3)),
            ]
        );
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the expected ranges, not a range of values"
    )]
    fn paired_lines_mark_their_changed_words() {
        let hunk = Hunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 1,
            section: ByteText::from(""),
            lines: vec![
                line(LineKind::Removed, Some(1), None, "\tlet total = price * 2;"),
                line(LineKind::Added, None, Some(1), "\tlet total = price * qty;"),
            ],
        };
        let doc = DiffDoc::new(
            diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk])]),
            &"a.rs".into(),
        );
        // After the tab (4 columns): `let total = price * ` is 20 columns.
        assert_eq!(doc.emphasis(0, 0, 0).as_deref(), Some(&[24..25][..]));
        assert_eq!(doc.emphasis(0, 0, 1).as_deref(), Some(&[24..27][..]));
        // Asked again, in the other order, out of range: the same answers.
        assert_eq!(doc.emphasis(0, 0, 1).as_deref(), Some(&[24..27][..]));
        assert_eq!(doc.emphasis(0, 0, 0).as_deref(), Some(&[24..25][..]));
        assert_eq!(doc.emphasis(0, 0, 2), None);
        assert_eq!(doc.emphasis(0, 1, 0), None);
        // What was asked does not make two documents differ.
        assert_eq!(doc, DiffDoc::new(doc.diff.clone(), &"a.rs".into()));
    }

    /// S67: each side of a hunk is coloured on its own lines. The removed lines open a string
    /// that they never close: the next removed line is in it, the added line after them (new
    /// side, a fresh state) is not, nor is the context line, which takes the new side's colours.
    /// Plain until the job runs; an LFS file has nothing to colour.
    #[test]
    fn each_side_of_a_hunk_is_coloured_on_its_own() {
        use crate::syntax::Class;
        let hunk = Hunk {
            old_start: 1,
            old_count: 3,
            new_start: 1,
            new_count: 2,
            section: ByteText::from(""),
            lines: vec![
                line(LineKind::Removed, Some(1), None, "let s = \"open"),
                line(LineKind::Removed, Some(2), None, "still"),
                line(LineKind::Added, None, Some(1), "let t = 1;"),
                line(LineKind::Context, Some(3), Some(2), "// note"),
            ],
        };
        let doc = DiffDoc::new(
            diff(vec![file(Change::Modified, "a.rs", "a.rs", vec![hunk])]),
            &"a.rs".into(),
        );
        assert_eq!(doc.code(0, 0, 0), None, "plain until coloured");
        let [colours] = doc.colours() else {
            panic!("one file")
        };
        colours.job(|| {}).expect("a job")();
        let class_at = |l, col: usize| {
            doc.code(0, 0, l)
                .and_then(|spans| spans.iter().find(|(r, _)| r.contains(&col)))
                .map(|(_, c)| *c)
        };
        assert_eq!(class_at(0, 0), Some(Class::Keyword));
        assert_eq!(class_at(0, 9), Some(Class::String));
        assert_eq!(
            class_at(1, 0),
            Some(Class::String),
            "old side, in the string"
        );
        assert_eq!(class_at(2, 0), Some(Class::Keyword), "new side, fresh");
        assert_eq!(class_at(2, 8), Some(Class::Constant));
        assert_eq!(class_at(3, 0), Some(Class::Comment));
        let lfs = doc.clone().with_lfs(&"a.rs".into(), true);
        assert!(lfs.colours()[0].job(|| {}).is_none());
    }
}
