//! Stage and unstage of hunks and single lines from the diff view (`index.stage_lines`,
//! `index.unstage_lines`), and their discard from the unstaged diff (`worktree.discard_lines`,
//! confirmed in the discard dialog, see [`crate::discard`]): which lines are selected, whether the file allows partial
//! selection, the references to send to the engine and the state of the buttons. Data only, no egui:
//! tested with unit tests.
//!
//! Lines are identified by the index of the view row ([`DiffDoc::rows`]): they are valid for the
//! loaded document, and the selection is cleared on every new document (after a write, a
//! reload or another file). Only added and removed lines can be selected, never context.

use crate::diff::{DiffDoc, DiffSource, DiffTarget, Row};
use crate::discard::LinesPick;
use crate::{Drag, Request, Tab};
use project_domain::{
    Change, DomainError, FileDiff, LineRef, PatchDirection, RepoPath, build_patch,
};
use project_engine::{DiffOptions, IndexLinesParams};
use project_i18n::tr;
use std::collections::BTreeSet;

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Click on a diff row (index in `DiffDoc::rows`): selects or deselects it;
    /// with Shift selects the range from the last clicked one.
    Select { row: usize, shift: bool },
    /// Dragging over the diff rows.
    Drag(Drag),
    /// Deselects all the diff rows.
    Clear,
    /// Stage (worktree diff) or unstage (index diff) the hunk with this index.
    Hunk(usize),
    /// Stage or unstage the selected lines.
    Selected,
    /// Discard the hunk with this index of the unstaged diff (after the confirmation).
    DiscardHunk(usize),
    /// Discard the selected lines of the unstaged diff (after the confirmation).
    DiscardSelected,
}

/// Whether the shown diff allows staging (or unstaging) hunks and lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Partial {
    /// No buttons: diff of a commit, or no changed line.
    Hidden,
    /// The file cannot be split into lines: the reason, to show.
    Unavailable(String),
    /// Hunks and lines can be moved in this direction.
    Available(PatchDirection),
    /// Hunks and lines could be moved in this direction, but the diff was read with whitespace
    /// ignored (S66): the engine says its lines cannot be staged, unstaged or discarded
    /// (`"partial": false`). The buttons are shown disabled with [`whitespace_reason`].
    WhitespaceIgnored(PatchDirection),
}

/// The direction for the diff of `source`: worktree → stage, index → unstage.
pub fn direction(source: DiffSource) -> Option<PatchDirection> {
    match source {
        DiffSource::Worktree => Some(PatchDirection::Stage),
        DiffSource::Index => Some(PatchDirection::Unstage),
        DiffSource::Commit(_) | DiffSource::Range { .. } => None,
    }
}

/// Decides whether the diff `doc` of `source` allows partial selection, with the same rules as the
/// domain's patch builder ([`build_patch`] refuses binaries, submodules, links, conflicts,
/// copies and renames in the stage).
pub fn partial(doc: &DiffDoc, source: DiffSource) -> Partial {
    let Some(direction) = direction(source) else {
        return Partial::Hidden;
    };
    // A file in Git LFS: its lines are pointer lines, which the engine refuses (S63).
    if doc.lfs {
        return Partial::Hidden;
    }
    let file = match &doc.diff.files[..] {
        [] => return Partial::Hidden,
        [file] => file,
        _ => {
            return Partial::Unavailable(tr!("diff-lines-type-changed"));
        }
    };
    match build_patch(file, &[], direction) {
        Err(DomainError::UnsupportedPatch { reason, .. }) => Partial::Unavailable(reason),
        Err(e) => Partial::Unavailable(e.to_string()),
        Ok(_) if file.line_refs().is_empty() => Partial::Hidden,
        Ok(_) if !doc.partial => Partial::WhitespaceIgnored(direction),
        Ok(_) => Partial::Available(direction),
    }
}

/// Why the hunk and line buttons are disabled in a diff read with whitespace ignored.
pub fn whitespace_reason(direction: PatchDirection) -> String {
    match direction {
        PatchDirection::Stage => tr!("diff-whitespace-no-stage"),
        PatchDirection::Unstage => tr!("diff-whitespace-no-unstage"),
    }
}

/// Whether hunks and lines of the diff `doc` of `source` can be discarded: `None` where there is
/// no discard (staged side, commits, no partial selection); `Some(false)` if the file is not a
/// plain modified file (deleted, renamed, new or `intent-to-add`), which the engine refuses:
/// the button is disabled with [`discard_unavailable`] as the reason. With whitespace ignored
/// the answer is the same (the button is shown) and [`LineButtons::blocked`] disables it.
pub fn discard_lines(doc: &DiffDoc, source: DiffSource) -> Option<bool> {
    if !matches!(
        partial(doc, source),
        Partial::Available(PatchDirection::Stage)
            | Partial::WhitespaceIgnored(PatchDirection::Stage)
    ) {
        return None;
    }
    let file = single_file(doc)?;
    Some(file.change == Change::Modified && file.old_path == file.new_path)
}

/// Why the lines of this file cannot be discarded one by one.
pub fn discard_unavailable() -> String {
    tr!("diff-discard-not-modified")
}

/// The file that lines and hunks refer to: the only one of the document.
fn single_file(doc: &DiffDoc) -> Option<&FileDiff> {
    match &doc.diff.files[..] {
        [file] => Some(file),
        _ => None,
    }
}

/// The reference of the view row `row`, if it is a changed row.
pub fn line_ref(doc: &DiffDoc, row: usize) -> Option<LineRef> {
    match doc.rows.get(row)? {
        Row::Line(f, h, l) => doc
            .diff
            .files
            .get(*f)?
            .hunks
            .get(*h)?
            .lines
            .get(*l)?
            .line_ref(),
        _ => None,
    }
}

/// True if row `row` can be selected: an added or removed row.
pub fn selectable(doc: &DiffDoc, row: usize) -> bool {
    line_ref(doc, row).is_some()
}

/// The selected lines of a diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineSelection {
    rows: BTreeSet<usize>,
    /// The last row clicked without Shift: a Shift+click selects from here.
    anchor: Option<usize>,
    /// During a drag: `true` if it selects, `false` if it deselects.
    drag: Option<bool>,
}

impl LineSelection {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Click on a row: selects or deselects it. With Shift it selects all the rows
    /// changed from the last clicked to this one, inclusive. Context rows are ignored.
    pub fn click(&mut self, doc: &DiffDoc, row: usize, shift: bool) {
        if !selectable(doc, row) {
            return;
        }
        match self.anchor {
            Some(anchor) if shift => self.set_range(doc, anchor, row, true),
            _ => {
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = Some(row);
            }
        }
    }

    /// Start of a drag on row `row`: if the row was not selected the
    /// drag selects, otherwise it deselects.
    pub fn drag_start(&mut self, doc: &DiffDoc, row: usize) {
        if !selectable(doc, row) {
            return;
        }
        let select = !self.rows.contains(&row);
        self.drag = Some(select);
        self.anchor = Some(row);
        self.set_range(doc, row, row, select);
    }

    /// The drag is on row `row`: the rows from the start to here take the state
    /// chosen at the start.
    pub fn drag_over(&mut self, doc: &DiffDoc, row: usize) {
        if let (Some(select), Some(anchor)) = (self.drag, self.anchor) {
            self.set_range(doc, anchor, row, select);
        }
    }

    pub fn drag_end(&mut self) {
        self.drag = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn set_range(&mut self, doc: &DiffDoc, a: usize, b: usize, select: bool) {
        let (from, to) = (a.min(b), a.max(b).min(doc.rows.len().saturating_sub(1)));
        for row in (from..=to).filter(|&r| selectable(doc, r)) {
            if select {
                self.rows.insert(row);
            } else {
                self.rows.remove(&row);
            }
        }
    }

    /// The references of the selected lines, in diff order.
    pub fn refs(&self, doc: &DiffDoc) -> Vec<LineRef> {
        self.rows.iter().filter_map(|&r| line_ref(doc, r)).collect()
    }
}

/// What to move: a whole hunk or the selected lines.
#[derive(Debug, Clone, Copy)]
pub enum Pick<'a> {
    /// The hunk with this index in the file.
    Hunk(usize),
    Selected(&'a LineSelection),
}

/// A line write to send to the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineWrite {
    pub direction: PatchDirection,
    pub path: RepoPath,
    /// Never empty.
    pub lines: Vec<LineRef>,
    /// The digest of the `FileDiff` seen (the same as the `digest` field of `diff.worktree`/
    /// `diff.index` read with `options`).
    pub digest: String,
    /// The options the diff seen was read with: its context is part of the digest, and the
    /// engine rereads the diff with it; whitespace is always shown (see [`Partial`]).
    pub options: DiffOptions,
    /// Description for messages, e.g. "Stage hunk 1 of src/lib.rs".
    pub label: String,
}

impl LineWrite {
    /// The id of the Registry command.
    pub fn command(&self) -> &'static str {
        match self.direction {
            PatchDirection::Stage => "index.stage_lines",
            PatchDirection::Unstage => "index.unstage_lines",
        }
    }

    pub fn params(&self) -> serde_json::Value {
        crate::params(IndexLinesParams {
            path: self.path.clone(),
            lines: self.lines.clone(),
            digest: self.digest.clone(),
            context: Some(self.options.context),
            whitespace: Some(self.options.whitespace),
        })
    }
}

/// The write for `pick` in the diff `doc` of `target`; `None` if the diff does not allow
/// partial selection or there is nothing to move (never an empty list of lines).
pub fn plan(doc: &DiffDoc, target: &DiffTarget, pick: Pick<'_>) -> Option<LineWrite> {
    let Partial::Available(direction) = partial(doc, target.source) else {
        return None;
    };
    let file = single_file(doc)?;
    let path = target.path.to_string_lossy();
    let (lines, label) = match pick {
        Pick::Hunk(h) => {
            let hunk = h + 1;
            let label = match direction {
                PatchDirection::Stage => tr!(
                    "diff-lines-label-stage-hunk",
                    hunk = hunk,
                    path = path.as_ref()
                ),
                PatchDirection::Unstage => {
                    tr!(
                        "diff-lines-label-unstage-hunk",
                        hunk = hunk,
                        path = path.as_ref()
                    )
                }
            };
            (file.hunks.get(h)?.line_refs(), label)
        }
        Pick::Selected(selection) => {
            let lines = selection.refs(doc);
            let n = lines.len();
            let label = match direction {
                PatchDirection::Stage => {
                    tr!("diff-lines-label-stage-lines", n = n, path = path.as_ref())
                }
                PatchDirection::Unstage => {
                    tr!(
                        "diff-lines-label-unstage-lines",
                        n = n,
                        path = path.as_ref()
                    )
                }
            };
            (lines, label)
        }
    };
    if lines.is_empty() {
        return None;
    }
    Some(LineWrite {
        direction,
        path: target.path.clone(),
        label,
        lines,
        digest: project_engine::file_digest_at(file, doc.options.context),
        options: doc.options,
    })
}

/// The lines to discard for `pick` in the unstaged diff `doc`: `None` if the file does not allow
/// it (see [`discard_lines`]) or there is nothing to discard.
pub fn discard_plan(
    doc: &DiffDoc,
    target: &DiffTarget,
    pick: Pick<'_>,
) -> Option<(RepoPath, LinesPick)> {
    if discard_lines(doc, target.source) != Some(true) {
        return None;
    }
    let write = plan(doc, target, pick)?;
    let hunk = match pick {
        Pick::Hunk(h) => Some(h),
        Pick::Selected(_) => None,
    };
    Some((
        write.path,
        LinesPick {
            lines: write.lines,
            digest: write.digest,
            options: write.options,
            hunk,
        },
    ))
}

/// State of the partial selection buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineButtons {
    pub direction: PatchDirection,
    /// "Stage hunk"/"Unstage hunk" on every header.
    pub hunks: bool,
    /// "Stage selected lines (N)".
    pub selected: bool,
    /// "Deselect".
    pub clear: bool,
    /// Selected lines.
    pub count: usize,
    /// "Discard hunk…"/"Discard lines…": `None` not shown (staged side), `Some(false)` shown
    /// disabled (the file cannot be discarded by line), `Some(true)` usable like `hunks` and
    /// `selected`.
    pub discard: Option<bool>,
    /// The diff was read with whitespace ignored: every button is disabled, with
    /// [`whitespace_reason`] instead of "wait for the write".
    pub blocked: bool,
}

impl LineButtons {
    /// Why a disabled "Stage hunk"/"Stage selected lines" is disabled.
    pub fn disabled_reason(&self) -> String {
        if self.blocked {
            whitespace_reason(self.direction)
        } else {
            tr!("diff-wait-write")
        }
    }

    /// Why a disabled "Discard hunk…"/"Discard lines…" is disabled.
    pub fn discard_disabled_reason(&self) -> String {
        if self.blocked {
            tr!("diff-whitespace-no-discard")
        } else if self.discard == Some(false) {
            discard_unavailable()
        } else {
            tr!("diff-wait-write")
        }
    }

    /// "Discard hunk…" can be clicked.
    pub fn discard_hunk(&self) -> bool {
        self.hunks && self.discard == Some(true)
    }

    /// "Discard lines…" can be clicked.
    pub fn discard_selected(&self) -> bool {
        self.selected && self.discard == Some(true)
    }
}

/// The buttons to show, `None` if the diff does not allow partial selection. `discard` is
/// [`discard_lines`]; `can_write` is false during a write or with a confirmation open.
pub fn buttons(
    partial: &Partial,
    discard: Option<bool>,
    selection: &LineSelection,
    can_write: bool,
) -> Option<LineButtons> {
    let (direction, blocked) = match partial {
        Partial::Available(direction) => (*direction, false),
        Partial::WhitespaceIgnored(direction) => (*direction, true),
        Partial::Hidden | Partial::Unavailable(_) => return None,
    };
    let can_write = can_write && !blocked;
    let count = selection.len();
    Some(LineButtons {
        direction,
        hunks: can_write,
        selected: can_write && count > 0,
        clear: count > 0,
        count,
        discard,
        blocked,
    })
}

impl Tab {
    /// The actions of this function, dispatched by [`Tab::apply`].
    pub(crate) fn apply_lines(&mut self, action: Action) {
        match action {
            Action::Select { row, shift } => {
                if let Some((_, doc, selection)) = self.selectable_diff() {
                    selection.click(doc, row, shift);
                }
            }
            Action::Drag(step) => {
                if let Some((_, doc, selection)) = self.selectable_diff() {
                    match step {
                        Drag::Start(row) => selection.drag_start(doc, row),
                        Drag::Over(row) => selection.drag_over(doc, row),
                        Drag::End => selection.drag_end(),
                    }
                }
            }
            Action::Clear => {
                if let Some((_, _, selection)) =
                    self.repo.as_mut().and_then(|r| r.diff.loaded_mut())
                {
                    selection.clear();
                }
            }
            Action::Hunk(h) => {
                let write = self.repo.as_ref().and_then(|r| {
                    if r.diff.is_reloading() {
                        return None;
                    }
                    let (target, doc, _) = r.diff.loaded()?;
                    plan(doc, target, Pick::Hunk(h))
                });
                if let Some(write) = write {
                    self.send_line_write(write);
                }
            }
            Action::Selected => {
                let write = self.repo.as_ref().and_then(|r| {
                    if r.diff.is_reloading() {
                        return None;
                    }
                    let (target, doc, selection) = r.diff.loaded()?;
                    plan(doc, target, Pick::Selected(selection))
                });
                if let Some(write) = write {
                    self.send_line_write(write);
                }
            }
            Action::DiscardHunk(h) => self.discard_lines(Pick::Hunk(h)),
            Action::DiscardSelected => {
                let selection = self
                    .repo
                    .as_ref()
                    .and_then(|r| r.diff.loaded())
                    .map(|(_, _, selection)| selection.clone());
                if let Some(selection) = selection {
                    self.discard_lines(Pick::Selected(&selection));
                }
            }
        }
    }

    /// Starts discarding `pick` from the loaded unstaged diff: the check, then the dialog.
    fn discard_lines(&mut self, pick: Pick<'_>) {
        let found = self.repo.as_ref().and_then(|r| {
            if r.diff.is_reloading() {
                return None;
            }
            let (target, doc, _) = r.diff.loaded()?;
            discard_plan(doc, target, pick)
        });
        if let Some((path, pick)) = found {
            self.start_discard(vec![path], Some(pick));
        }
    }

    /// Sends the stage or unstage of lines, like [`Tab::send_write`]: never two writes
    /// together, nor with a confirmation open.
    pub(crate) fn send_line_write(&mut self, write: LineWrite) {
        if self.executor.writing().is_some() || write.lines.is_empty() {
            return;
        }
        let generation = self.generation;
        let Some(repo) = &mut self.repo else {
            return;
        };
        if repo.modal_open() {
            return;
        }
        repo.write_error = None;
        repo.write_label = Some(write.label.clone());
        self.submit(write.command(), write.params(), Request::Write(generation));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_domain::{ByteText, Change, Diff, Hunk, Line, LineKind, Oid};

    fn line(kind: LineKind, old: Option<u32>, new: Option<u32>) -> Line {
        Line {
            kind,
            old_line: old,
            new_line: new,
            content: ByteText::from("x"),
            no_newline: false,
        }
    }

    fn file(hunks: Vec<Hunk>) -> FileDiff {
        FileDiff {
            old_path: "a.rs".into(),
            new_path: "a.rs".into(),
            change: Change::Modified,
            similarity: None,
            old_mode: Some(0o100644),
            new_mode: Some(0o100644),
            old_oid: Some(Oid::from_bytes([1; 20])),
            new_oid: Some(Oid::from_bytes([2; 20])),
            binary: false,
            hunks,
        }
    }

    /// Two hunks: `ctx -1 +1 +2 ctx` and `-9 +9`.
    fn two_hunks() -> FileDiff {
        let first = Hunk {
            old_start: 1,
            old_count: 3,
            new_start: 1,
            new_count: 4,
            section: ByteText::from(""),
            lines: vec![
                line(LineKind::Context, Some(1), Some(1)),
                line(LineKind::Removed, Some(2), None),
                line(LineKind::Added, None, Some(2)),
                line(LineKind::Added, None, Some(3)),
                line(LineKind::Context, Some(3), Some(4)),
            ],
        };
        let second = Hunk {
            old_start: 9,
            old_count: 1,
            new_start: 10,
            new_count: 1,
            section: ByteText::from(""),
            lines: vec![
                line(LineKind::Removed, Some(9), None),
                line(LineKind::Added, None, Some(10)),
            ],
        };
        file(vec![first, second])
    }

    fn doc(files: Vec<FileDiff>) -> DiffDoc {
        DiffDoc::new(Diff { files }, &"a.rs".into())
    }

    fn worktree() -> DiffTarget {
        DiffTarget {
            source: DiffSource::Worktree,
            path: "a.rs".into(),
        }
    }

    // Rows of the `two_hunks` view: 0 file, 1 hunk, 2 ctx, 3 -2, 4 +2, 5 +3, 6 ctx,
    // 7 hunk, 8 -9, 9 +10.

    #[test]
    fn only_changed_lines_are_selectable() {
        let d = doc(vec![two_hunks()]);
        let selectable: Vec<usize> = (0..d.rows.len()).filter(|&r| selectable(&d, r)).collect();
        assert_eq!(selectable, [3, 4, 5, 8, 9]);
        let mut s = LineSelection::default();
        for row in [0, 1, 2, 6, 7, 99] {
            s.click(&d, row, false);
        }
        assert!(s.is_empty());
    }

    #[test]
    fn click_toggles_and_shift_selects_a_range() {
        let d = doc(vec![two_hunks()]);
        let mut s = LineSelection::default();
        s.click(&d, 4, false);
        assert!(s.contains(4));
        assert_eq!(s.refs(&d), [LineRef::New(2)]);
        s.click(&d, 4, false);
        assert!(s.is_empty());

        // Shift+click: from the last clicked row, skipping context and headers.
        s.click(&d, 3, false);
        s.click(&d, 9, true);
        assert_eq!(
            s.refs(&d),
            [
                LineRef::Old(2),
                LineRef::New(2),
                LineRef::New(3),
                LineRef::Old(9),
                LineRef::New(10)
            ]
        );
        // Also backwards, and without a previous Shift+click it is a normal click.
        let mut s = LineSelection::default();
        s.click(&d, 5, true);
        assert_eq!(s.refs(&d), [LineRef::New(3)]);
        s.click(&d, 3, true);
        assert_eq!(s.len(), 3);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn dragging_selects_or_deselects_from_the_start() {
        let d = doc(vec![two_hunks()]);
        let mut s = LineSelection::default();
        s.drag_start(&d, 3);
        assert!(s.is_dragging());
        s.drag_over(&d, 8);
        s.drag_end();
        assert_eq!(s.len(), 4);
        assert!(!s.contains(9));
        // From a selected row the drag deselects.
        s.drag_start(&d, 4);
        s.drag_over(&d, 5);
        s.drag_end();
        assert_eq!(s.refs(&d), [LineRef::Old(2), LineRef::Old(9)]);
        // Without a drag in progress nothing happens.
        s.drag_over(&d, 9);
        assert!(!s.contains(9));
    }

    #[test]
    fn hunks_and_selections_become_line_refs() {
        let d = doc(vec![two_hunks()]);
        let target = worktree();
        let hunk = plan(&d, &target, Pick::Hunk(1)).unwrap();
        assert_eq!(hunk.lines, [LineRef::Old(9), LineRef::New(10)]);
        assert_eq!(hunk.command(), "index.stage_lines");
        assert_eq!(hunk.label, "Stage hunk 2 of a.rs");
        assert_eq!(hunk.digest, project_engine::file_digest(&d.diff.files[0]));
        assert_eq!(hunk.digest.len(), 32);
        assert_eq!(
            hunk.params(),
            serde_json::json!({
                "path": "a.rs",
                "lines": [{ "old": 9 }, { "new": 10 }],
                "digest": hunk.digest,
                "context": 3,
                "whitespace": "show",
            })
        );
        assert!(plan(&d, &target, Pick::Hunk(5)).is_none());

        let mut s = LineSelection::default();
        assert!(
            plan(&d, &target, Pick::Selected(&s)).is_none(),
            "never empty"
        );
        s.click(&d, 5, false);
        let index = DiffTarget {
            source: DiffSource::Index,
            path: "a.rs".into(),
        };
        let write = plan(&d, &index, Pick::Selected(&s)).unwrap();
        assert_eq!(write.command(), "index.unstage_lines");
        assert_eq!(write.lines, [LineRef::New(3)]);
        assert_eq!(write.label, "Unstage 1 line of a.rs");

        let commit = DiffTarget::commit(Oid::from_bytes([3; 20]), "a.rs".into());
        assert!(plan(&d, &commit, Pick::Hunk(0)).is_none());
    }

    #[test]
    fn unsupported_files_explain_why() {
        let d = doc(vec![two_hunks()]);
        assert_eq!(
            partial(&d, DiffSource::Worktree),
            Partial::Available(PatchDirection::Stage)
        );
        assert_eq!(
            partial(&d, DiffSource::Index),
            Partial::Available(PatchDirection::Unstage)
        );
        assert_eq!(
            partial(&d, DiffSource::Commit(Oid::from_bytes([3; 20]))),
            Partial::Hidden
        );

        let mut binary = file(Vec::new());
        binary.binary = true;
        let Partial::Unavailable(reason) = partial(&doc(vec![binary]), DiffSource::Worktree) else {
            panic!("binary");
        };
        assert!(reason.contains("binary"), "{reason}");

        let mut link = two_hunks();
        link.new_mode = Some(0o120000);
        link.old_mode = Some(0o120000);
        assert!(matches!(
            partial(&doc(vec![link]), DiffSource::Index),
            Partial::Unavailable(r) if r.contains("link")
        ));

        // A rename can be split only in the index diff.
        let mut renamed = two_hunks();
        renamed.change = Change::Renamed;
        renamed.old_path = "b.rs".into();
        let d = doc(vec![renamed]);
        assert!(matches!(
            partial(&d, DiffSource::Worktree),
            Partial::Unavailable(_)
        ));
        assert!(matches!(
            partial(&d, DiffSource::Index),
            Partial::Available(_)
        ));

        // Type change: two files on the same path.
        let mut deleted = two_hunks();
        deleted.change = Change::Deleted;
        let typechange = doc(vec![deleted, two_hunks()]);
        assert!(matches!(
            partial(&typechange, DiffSource::Worktree),
            Partial::Unavailable(r) if r.contains("type")
        ));
        assert!(plan(&typechange, &worktree(), Pick::Hunk(0)).is_none());

        // Mode change only: no lines, no buttons.
        let mut mode = file(Vec::new());
        mode.new_mode = Some(0o100755);
        assert_eq!(
            partial(&doc(vec![mode]), DiffSource::Worktree),
            Partial::Hidden
        );
        assert_eq!(
            partial(&doc(Vec::new()), DiffSource::Worktree),
            Partial::Hidden
        );
    }

    #[test]
    fn buttons_follow_selection_and_writes() {
        let d = doc(vec![two_hunks()]);
        let available = partial(&d, DiffSource::Worktree);
        let discard = discard_lines(&d, DiffSource::Worktree);
        assert_eq!(discard, Some(true));
        let mut s = LineSelection::default();
        let b = buttons(&available, discard, &s, true).unwrap();
        assert!(b.hunks && !b.selected && !b.clear);
        assert!(b.discard_hunk() && !b.discard_selected());
        assert_eq!(b.count, 0);
        s.click(&d, 3, false);
        s.click(&d, 4, false);
        let b = buttons(&available, discard, &s, true).unwrap();
        assert!(b.hunks && b.selected && b.clear);
        assert!(b.discard_hunk() && b.discard_selected());
        assert_eq!(b.count, 2);
        // During a write one can only deselect.
        let b = buttons(&available, discard, &s, false).unwrap();
        assert!(!b.hunks && !b.selected && b.clear);
        assert!(!b.discard_hunk() && !b.discard_selected());
        // A file that cannot be discarded by line: stage yes, discard no.
        let b = buttons(&available, Some(false), &s, true).unwrap();
        assert!(b.hunks && b.selected && !b.discard_hunk() && !b.discard_selected());
        assert_eq!(buttons(&Partial::Hidden, None, &s, true), None);
        assert_eq!(
            buttons(&Partial::Unavailable("binary".to_owned()), None, &s, true),
            None
        );
    }

    /// S66: a diff read with whitespace ignored (the engine's `"partial": false`) shows its
    /// hunk and line buttons disabled, with the reason, and gives no write.
    #[test]
    fn whitespace_ignored_disables_the_buttons_with_the_reason() {
        use project_engine::DiffWhitespace;
        let ignored = DiffOptions {
            whitespace: DiffWhitespace::IgnoreAll,
            context: 3,
        };
        let d = doc(vec![two_hunks()]).with_options(ignored, false);
        let target = worktree();
        let stage = Partial::WhitespaceIgnored(PatchDirection::Stage);
        assert_eq!(partial(&d, DiffSource::Worktree), stage);
        assert_eq!(
            partial(&d, DiffSource::Index),
            Partial::WhitespaceIgnored(PatchDirection::Unstage)
        );
        // A commit has no buttons either way.
        let commit = DiffSource::Commit(Oid::from_bytes([1; 20]));
        assert_eq!(partial(&d, commit), Partial::Hidden);
        // Nothing is sent: not a hunk, not lines, not a discard.
        assert!(plan(&d, &target, Pick::Hunk(0)).is_none());
        assert!(discard_plan(&d, &target, Pick::Hunk(0)).is_none());
        // The rows cannot be selected, so no selection can be written later either.
        assert!(line_ref(&d, 3).is_some(), "a changed row");

        // The buttons are there, all disabled, each with the reason; "Discard" too.
        let discard = discard_lines(&d, DiffSource::Worktree);
        assert_eq!(discard, Some(true), "shown, and disabled by `blocked`");
        let b = buttons(&stage, discard, &LineSelection::default(), true).unwrap();
        assert!(b.blocked && !b.hunks && !b.selected);
        assert!(!b.discard_hunk() && !b.discard_selected());
        assert_eq!(
            b.disabled_reason(),
            "Whitespace is ignored: show whitespace to stage by hunk or by line"
        );
        assert_eq!(
            b.discard_disabled_reason(),
            "Whitespace is ignored: show whitespace to discard by hunk or by line"
        );
        let unstage = partial(&d, DiffSource::Index);
        assert_eq!(discard_lines(&d, DiffSource::Index), None);
        let b = buttons(&unstage, None, &LineSelection::default(), true).unwrap();
        assert!(b.blocked && !b.hunks);
        assert_eq!(
            b.disabled_reason(),
            "Whitespace is ignored: show whitespace to unstage by hunk or by line"
        );

        // Driven by what the engine answered, not by the options alone: `partial: false`
        // with the default options blocks too.
        let d = doc(vec![two_hunks()]).with_options(DiffOptions::default(), false);
        assert_eq!(partial(&d, DiffSource::Worktree), stage);
        // With whitespace shown the reasons are the usual ones.
        let d = doc(vec![two_hunks()]);
        let available = partial(&d, DiffSource::Worktree);
        let b = buttons(&available, Some(false), &LineSelection::default(), false).unwrap();
        assert!(!b.blocked);
        assert_eq!(b.disabled_reason(), "Wait for the current write to finish");
        assert_eq!(b.discard_disabled_reason(), discard_unavailable());
    }

    /// The diff of `path` of the sample repo as the tab reads it ([`crate::Tab`]): the command
    /// with `options`, the answer decoded into the document. Also the digest the engine sent.
    fn read_with(
        registry: &project_engine::Registry,
        session: &mut project_engine::Session,
        source: DiffSource,
        path: &RepoPath,
        options: DiffOptions,
    ) -> (DiffTarget, DiffDoc, Option<String>) {
        let target = DiffTarget {
            source,
            path: path.clone(),
        };
        let (command, params) = target.request(options);
        let value = registry.run(command, session, params).unwrap();
        let read: project_engine::DiffWithDigests = serde_json::from_value(value.clone()).unwrap();
        let digest = read.files.first().and_then(|f| f.digest.clone());
        let answer: crate::diff::DiffAnswer = serde_json::from_value(value).unwrap();
        (target, answer.into_doc(path), digest)
    }

    fn sample_session() -> (project_engine::Registry, project_engine::Session) {
        use project_engine::{MemoryOpener, Registry, Session};
        let registry = Registry::builtin();
        let mut session = Session::new(std::sync::Arc::new(MemoryOpener::sample()));
        let open = serde_json::json!({ "path": MemoryOpener::SAMPLE_PATH });
        registry.run("repo.open", &mut session, open).unwrap();
        (registry, session)
    }

    /// S66, end to end on the `MemoryBackend`: selected lines and a hunk staged, unstaged and
    /// discarded from a diff read with 10 lines of context and with the whole file. The write
    /// carries that context and the digest of the diff seen with it (the one the engine sent),
    /// and leaves the same index as the same lines staged from the diff with 3 lines.
    #[test]
    fn lines_of_a_diff_with_another_context_are_written_with_that_context() {
        use project_engine::EngineError;
        let path = RepoPath::from("src/lib.rs");
        // What staging the first changed line leaves in the index.
        let stage_first = |context: u32| {
            let (registry, mut session) = sample_session();
            let options = DiffOptions::with_context(context);
            let (target, d, digest) = read_with(
                &registry,
                &mut session,
                DiffSource::Worktree,
                &path,
                options,
            );
            assert_eq!(
                d.options, options,
                "the engine read it with the options asked"
            );
            assert!(d.partial);
            let mut s = LineSelection::default();
            let first = (0..d.rows.len()).find(|&r| selectable(&d, r)).unwrap();
            s.click(&d, first, false);
            let write = plan(&d, &target, Pick::Selected(&s)).unwrap();
            assert_eq!(write.command(), "index.stage_lines");
            assert_eq!(Some(write.digest.clone()), digest, "the engine's digest");
            let params = write.params();
            assert_eq!(params["context"], context);
            assert_eq!(params["whitespace"], "show");
            registry
                .run(write.command(), &mut session, params.clone())
                .unwrap_or_else(|e| panic!("context {context}: {e}"));
            // The same selection again: the diff changed, the digest is stale.
            let stale = registry.run(write.command(), &mut session, params);
            assert!(matches!(stale, Err(EngineError::StaleDiff { .. })));
            let default = DiffOptions::default();
            let (_, staged, _) =
                read_with(&registry, &mut session, DiffSource::Index, &path, default);
            (staged.diff, write, d)
        };
        let (expected, three, _) = stage_first(DiffOptions::DEFAULT_CONTEXT);
        for context in [10, DiffOptions::MAX_CONTEXT] {
            let (staged, write, d) = stage_first(context);
            assert_eq!(staged, expected, "context {context}: the same index");
            assert_eq!(write.lines, three.lines);
            assert_ne!(write.digest, three.digest, "the context is in the digest");
            assert_eq!(
                write.digest,
                project_engine::file_digest_at(&d.diff.files[0], context)
            );
        }

        // The digest of a diff with 10 lines sent without its context is refused: the two
        // travel together.
        let (registry, mut session) = sample_session();
        let ten = DiffOptions::with_context(10);
        let (target, d, _) = read_with(&registry, &mut session, DiffSource::Worktree, &path, ten);
        let write = plan(&d, &target, Pick::Hunk(0)).unwrap();
        let mut alone = write.params();
        alone.as_object_mut().unwrap().remove("context");
        let refused = registry.run(write.command(), &mut session, alone);
        assert!(matches!(refused, Err(EngineError::StaleDiff { .. })));
        // The hunk with its context: staged, then unstaged from the index diff read whole.
        registry
            .run(write.command(), &mut session, write.params())
            .unwrap();
        let whole = DiffOptions::with_context(DiffOptions::MAX_CONTEXT);
        let (target, d, _) = read_with(&registry, &mut session, DiffSource::Index, &path, whole);
        let write = plan(&d, &target, Pick::Hunk(0)).unwrap();
        assert_eq!(write.command(), "index.unstage_lines");
        assert_eq!(write.params()["context"], DiffOptions::MAX_CONTEXT);
        registry
            .run(write.command(), &mut session, write.params())
            .unwrap();

        // Discard: the pick carries the options, the check and the confirmed write pass.
        let (target, d, _) = read_with(&registry, &mut session, DiffSource::Worktree, &path, whole);
        let (file, pick) = discard_plan(&d, &target, Pick::Hunk(0)).unwrap();
        assert_eq!(pick.options, whole);
        let mut b = crate::discard::DiscardBox::default();
        let check = b.start_lines(file, pick).unwrap();
        assert_eq!(check["context"], DiffOptions::MAX_CONTEXT);
        let err = registry
            .run(crate::discard::LINES_COMMAND, &mut session, check)
            .unwrap_err();
        assert!(matches!(err, EngineError::ConfirmRequired { .. }), "{err}");
        let detail = crate::ErrorKind::detail(&err);
        let kind = Some(crate::ErrorKind::of(&err));
        b.receive(Err(err.text()), kind, detail);
        let send = b.confirmed().unwrap();
        assert_eq!(send["context"], DiffOptions::MAX_CONTEXT);
        registry
            .run(crate::discard::LINES_COMMAND, &mut session, send)
            .unwrap();
    }

    /// With whitespace ignored the engine answers `"partial": false` and no digest: the
    /// document read from it has its buttons blocked.
    #[test]
    fn a_diff_read_with_whitespace_ignored_is_blocked_by_the_answer() {
        use project_engine::DiffWhitespace;
        let path = RepoPath::from("src/lib.rs");
        let (registry, mut session) = sample_session();
        for whitespace in [DiffWhitespace::IgnoreChange, DiffWhitespace::IgnoreAll] {
            let options = DiffOptions {
                whitespace,
                context: 25,
            };
            let (target, d, digest) = read_with(
                &registry,
                &mut session,
                DiffSource::Worktree,
                &path,
                options,
            );
            assert_eq!(digest, None);
            assert_eq!(d.options, options);
            assert!(!d.partial && d.whitespace_ignored());
            assert_eq!(
                partial(&d, target.source),
                Partial::WhitespaceIgnored(PatchDirection::Stage)
            );
            assert!(plan(&d, &target, Pick::Hunk(0)).is_none());
        }
    }

    #[test]
    fn only_modified_files_in_the_unstaged_diff_are_discarded_by_line() {
        let d = doc(vec![two_hunks()]);
        let target = worktree();
        let index = DiffTarget {
            source: DiffSource::Index,
            path: "a.rs".into(),
        };
        // Staged side and commits: no discard.
        assert_eq!(discard_lines(&d, DiffSource::Index), None);
        assert!(discard_plan(&d, &index, Pick::Hunk(0)).is_none());
        let commit = DiffTarget::commit(Oid::from_bytes([3; 20]), "a.rs".into());
        assert!(discard_plan(&d, &commit, Pick::Hunk(0)).is_none());

        let (path, pick) = discard_plan(&d, &target, Pick::Hunk(1)).unwrap();
        assert_eq!(path, RepoPath::from("a.rs"));
        assert_eq!(pick.lines, [LineRef::Old(9), LineRef::New(10)]);
        assert_eq!(pick.hunk, Some(1));
        assert_eq!(pick.digest, project_engine::file_digest(&d.diff.files[0]));

        let mut s = LineSelection::default();
        assert!(discard_plan(&d, &target, Pick::Selected(&s)).is_none());
        s.click(&d, 3, false);
        let (_, pick) = discard_plan(&d, &target, Pick::Selected(&s)).unwrap();
        assert_eq!((pick.lines, pick.hunk), (vec![LineRef::Old(2)], None));

        // Deleted or new in the worktree: the stage buttons stay, discard is disabled.
        for change in [Change::Deleted, Change::Added] {
            let mut other = two_hunks();
            other.change = change;
            let d = doc(vec![other]);
            assert_eq!(discard_lines(&d, DiffSource::Worktree), Some(false));
            assert!(discard_plan(&d, &target, Pick::Hunk(0)).is_none());
        }
        assert!(discard_unavailable().contains("modified"));
    }

    /// The full path with the sample repo, as the UI does it: `diff.worktree` of
    /// `src/lib.rs` read as `Diff`, the stage of the first hunk with the digest computed by the UI,
    /// then the unstage of the same hunk from the index diff.
    #[test]
    fn staging_a_hunk_with_the_sample_repo() {
        use crate::stage::{Follow, Side, StageLists, follow};
        use project_domain::Status;
        use project_engine::{MemoryOpener, Registry, Session};
        use serde_json::json;
        use std::sync::Arc;

        let registry = Registry::builtin();
        let mut session = Session::new(Arc::new(MemoryOpener::sample()));
        registry
            .run(
                "repo.open",
                &mut session,
                json!({ "path": MemoryOpener::SAMPLE_PATH }),
            )
            .unwrap();
        let path = RepoPath::from("src/lib.rs");
        let read = |session: &mut Session, source: DiffSource| {
            let target = DiffTarget {
                source,
                path: path.clone(),
            };
            let (command, params) = target.request(DiffOptions::default());
            let value = registry.run(command, session, params).unwrap();
            let read: project_engine::DiffWithDigests = serde_json::from_value(value).unwrap();
            let digest = read.files.first().and_then(|f| f.digest.clone());
            let diff = Diff {
                files: read.files.into_iter().map(|f| f.file).collect(),
            };
            (target, DiffDoc::new(diff, &path), digest)
        };

        let (target, d, digest) = read(&mut session, DiffSource::Worktree);
        assert_eq!(
            d.diff.files[0].hunks.len(),
            2,
            "two hunks in the sample repo"
        );
        let write = plan(&d, &target, Pick::Hunk(0)).unwrap();
        // The digest computed by the UI is the one the engine sent.
        assert_eq!(Some(write.digest.clone()), digest);
        let out = registry
            .run(write.command(), &mut session, write.params())
            .unwrap();
        let lists =
            StageLists::new(&serde_json::from_value::<Status>(out["status"].clone()).unwrap());
        assert_eq!(follow(&lists, Side::Unstaged, &path), Follow::Reload);
        assert!(lists.contains(Side::Staged, &path));
        let (_, d, _) = read(&mut session, DiffSource::Worktree);
        assert_eq!(d.diff.files[0].hunks.len(), 1, "the second hunk remains");

        // A selection made on an old diff is refused.
        let stale = registry.run(write.command(), &mut session, write.params());
        assert!(matches!(
            stale,
            Err(project_engine::EngineError::StaleDiff { .. })
        ));

        let (target, d, _) = read(&mut session, DiffSource::Index);
        let mut s = LineSelection::default();
        let first = (0..d.rows.len()).find(|&r| selectable(&d, r)).unwrap();
        s.click(&d, first, false);
        let write = plan(&d, &target, Pick::Selected(&s)).unwrap();
        assert_eq!(write.command(), "index.unstage_lines");
        registry
            .run(write.command(), &mut session, write.params())
            .unwrap();
    }
}
