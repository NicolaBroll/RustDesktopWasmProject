//! The files of a commit (S69): the commit menu's "Browse the files of this commit" puts the
//! whole tree of the commit in the details panel, in place of the changed-file list, and a file
//! of it opens read-only in the center. Data only, no egui: tested with unit tests. Contract in
//! `impl-docs/git/reading.md`, "Files at a revision (S69)".
//!
//! - **Lazy folders**: `repo.tree` lists one folder per call. The root is asked for when the
//!   tree opens, a folder the first time it is opened; what was read stays while the tree is on
//!   the same commit, so closing and opening a folder again asks for nothing.
//! - **Requests**: reads, in the background. Every request has a number; an answer whose number
//!   is not the one in flight (the tree was closed, another commit browsed, another file opened)
//!   is discarded, and the replaced request is cancelled ([`TreeBox::take_cancel`]).
//! - **The file** is read with `file.show` (1 MiB at most, the engine's default): its text with
//!   line numbers, the code colours of S67 (a background job, as for the blame), or what
//!   replaces it: a binary file, a truncated one, a Git LFS pointer.

use crate::diff::{MAX_LINE_COLS, number_width};
use crate::syntax::Colours;
use crate::{Request, Tab, Ticket};
use project_domain::{Oid, RepoPath};
use project_engine::{FileContent, FileShowParams, RepoTreeParams, RepoTreeResult, TreeEntry};
use std::collections::{HashMap, HashSet};

/// The id of the command that lists a folder.
pub const TREE: &str = "repo.tree";
/// The id of the command that reads a file.
pub const SHOW: &str = "file.show";

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// "Browse the files of this commit": the tree of the commit in the details panel.
    Browse(Oid),
    /// Back to the changed files of the commit: the tree and its open file close.
    Changes,
    /// Opens or closes a folder of the tree.
    Toggle(RepoPath),
    /// Opens a file (or link) of the tree, read-only, in the center.
    Open(RepoPath),
    /// Closes the file.
    CloseFile,
    /// Asks again for a folder that failed (`None`: the root).
    RetryFolder(Option<RepoPath>),
    /// Asks again for the file that failed.
    RetryFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Job {
    seq: u64,
    ticket: Option<Ticket>,
}

/// A folder of the tree.
#[derive(Debug)]
enum Folder {
    /// To ask for at the next [`TreeBox::want`].
    Wanted,
    Loading(Job),
    Ready(Vec<TreeEntry>),
    Failed(String),
}

/// A row of the tree as drawn, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// An entry; `open` for a folder whose content is shown below it.
    Entry {
        depth: usize,
        entry: TreeEntry,
        open: bool,
    },
    /// The content of the folder above is on its way.
    Loading { depth: usize },
    /// The folder above (`None`: the root) could not be read.
    Failed {
        depth: usize,
        folder: Option<RepoPath>,
        error: String,
    },
    /// The folder above is empty (only the root can be: git has no empty folders).
    Empty { depth: usize },
}

/// The tree of one commit.
#[derive(Debug)]
pub struct Browse {
    pub rev: Oid,
    /// The folders read or asked for; `None` is the root.
    folders: HashMap<Option<RepoPath>, Folder>,
    /// The folders opened.
    open: HashSet<RepoPath>,
    rows: Vec<Row>,
}

impl Browse {
    fn new(rev: Oid) -> Self {
        let mut browse = Self {
            rev,
            folders: HashMap::from([(None, Folder::Wanted)]),
            open: HashSet::new(),
            rows: Vec::new(),
        };
        browse.rebuild();
        browse
    }

    /// The rows to draw.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// True if the folder `path` is open.
    #[cfg(test)]
    pub fn is_open(&self, path: &RepoPath) -> bool {
        self.open.contains(path)
    }

    /// The rows again, after a folder changed.
    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        self.push_rows(None, 0, &mut rows);
        self.rows = rows;
    }

    fn push_rows(&self, folder: Option<&RepoPath>, depth: usize, rows: &mut Vec<Row>) {
        match self.folders.get(&folder.cloned()) {
            None | Some(Folder::Wanted | Folder::Loading(_)) => rows.push(Row::Loading { depth }),
            Some(Folder::Failed(error)) => rows.push(Row::Failed {
                depth,
                folder: folder.cloned(),
                error: error.clone(),
            }),
            Some(Folder::Ready(entries)) if entries.is_empty() => rows.push(Row::Empty { depth }),
            Some(Folder::Ready(entries)) => {
                for entry in entries {
                    let open = entry.kind == project_engine::TreeKind::Dir
                        && self.open.contains(&entry.path);
                    rows.push(Row::Entry {
                        depth,
                        entry: entry.clone(),
                        open,
                    });
                    if open {
                        self.push_rows(Some(&entry.path), depth + 1, rows);
                    }
                }
            }
        }
    }
}

/// A file of a commit open read-only.
#[derive(Debug)]
pub struct RevFile {
    /// The commit.
    pub rev: Oid,
    pub path: RepoPath,
    job: Option<Job>,
    doc: Option<Result<FileDoc, String>>,
}

impl RevFile {
    /// What was read: `None` while it is on its way.
    pub fn doc(&self) -> Option<Result<&FileDoc, &str>> {
        self.doc
            .as_ref()
            .map(|d| d.as_ref().map_err(String::as_str))
    }
}

/// A file ready to draw.
#[derive(Debug)]
pub struct FileDoc {
    pub content: FileContent,
    /// The lines of the text, without the line ends (none for a binary file).
    pub lines: Vec<String>,
    /// Digits of the last line number.
    pub number_width: usize,
    /// Columns of the widest line (at most [`MAX_LINE_COLS`]).
    pub max_cols: usize,
    /// The code colours of the lines (S67), filled off the UI thread.
    pub colours: Colours,
}

impl FileDoc {
    pub fn new(content: FileContent) -> Self {
        let lines: Vec<String> = match &content.text {
            Some(text) if !text.is_empty() => {
                let text = text.strip_suffix('\n').unwrap_or(text);
                text.split('\n')
                    .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
                    .collect()
            }
            _ => Vec::new(),
        };
        let max_cols = lines
            .iter()
            .map(|l| l.chars().count() + l.matches('\t').count() * 7)
            .max()
            .unwrap_or(0)
            .min(MAX_LINE_COLS);
        let number_width = number_width(u32::try_from(lines.len()).unwrap_or(u32::MAX));
        // A pointer or a link target is not code.
        let colours = if content.lfs_pointer || is_link(content.mode) {
            Colours::default()
        } else {
            Colours::of_file(&content.path.to_string_lossy(), lines.iter().cloned())
        };
        Self {
            content,
            lines,
            number_width,
            max_cols,
            colours,
        }
    }

    /// The file is a symbolic link: its text is the target.
    pub fn is_link(&self) -> bool {
        is_link(self.content.mode)
    }
}

fn is_link(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

/// A request to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub command: &'static str,
    pub params: serde_json::Value,
    pub seq: u64,
}

/// The tree being browsed and the file open from it.
#[derive(Debug, Default)]
pub struct TreeBox {
    browse: Option<Browse>,
    file: Option<RevFile>,
    next: u64,
    /// Tickets of replaced requests, to cancel.
    cancel: Vec<Ticket>,
}

impl TreeBox {
    /// The tree shown, if any.
    pub fn browse(&self) -> Option<&Browse> {
        self.browse.as_ref()
    }

    /// The tree of commit `rev`, if it is the one shown.
    pub fn browse_of(&self, rev: Oid) -> Option<&Browse> {
        self.browse.as_ref().filter(|b| b.rev == rev)
    }

    /// The file open, if any.
    pub fn file(&self) -> Option<&RevFile> {
        self.file.as_ref()
    }

    /// Shows the tree of `rev`; the same commit keeps what was read.
    pub fn open(&mut self, rev: Oid) {
        if self.browse.as_ref().is_some_and(|b| b.rev == rev) {
            return;
        }
        self.close();
        self.browse = Some(Browse::new(rev));
    }

    /// Closes the tree and its file: the requests in flight are cancelled.
    pub fn close(&mut self) {
        if let Some(browse) = self.browse.take() {
            for folder in browse.folders.into_values() {
                if let Folder::Loading(job) = folder {
                    self.forget(Some(job));
                }
            }
        }
        self.close_file();
    }

    /// Closes the file only.
    pub fn close_file(&mut self) {
        if let Some(file) = self.file.take() {
            self.forget(file.job);
        }
    }

    fn forget(&mut self, job: Option<Job>) {
        if let Some(ticket) = job.and_then(|j| j.ticket) {
            self.cancel.push(ticket);
        }
    }

    /// Opens or closes the folder `path`; the first time, its content is asked for.
    pub fn toggle(&mut self, path: RepoPath) {
        let Some(browse) = &mut self.browse else {
            return;
        };
        if !browse.open.remove(&path) {
            browse
                .folders
                .entry(Some(path.clone()))
                .or_insert(Folder::Wanted);
            browse.open.insert(path);
        }
        browse.rebuild();
    }

    /// Asks again for the folder that failed.
    pub fn retry_folder(&mut self, folder: Option<RepoPath>) {
        let Some(browse) = &mut self.browse else {
            return;
        };
        if let Some(state) = browse.folders.get_mut(&folder)
            && matches!(state, Folder::Failed(_))
        {
            *state = Folder::Wanted;
            browse.rebuild();
        }
    }

    /// Opens the file `path` of the commit browsed, read-only. The same file keeps what was read.
    pub fn open_file(&mut self, path: RepoPath) {
        let Some(rev) = self.browse.as_ref().map(|b| b.rev) else {
            return;
        };
        if self
            .file
            .as_ref()
            .is_some_and(|f| f.rev == rev && f.path == path)
        {
            return;
        }
        self.close_file();
        self.file = Some(RevFile {
            rev,
            path,
            job: None,
            doc: None,
        });
    }

    /// Asks again for the file that failed.
    pub fn retry_file(&mut self) {
        if let Some(file) = &mut self.file
            && matches!(file.doc, Some(Err(_)))
        {
            file.doc = None;
        }
    }

    /// The requests to send: the folders asked for and the file, if not read yet and not in
    /// flight. Called on every frame.
    pub fn want(&mut self) -> Vec<Want> {
        let mut out = Vec::new();
        if let Some(browse) = &mut self.browse {
            let rev = browse.rev.to_string();
            let mut wanted: Vec<Option<RepoPath>> = browse
                .folders
                .iter()
                .filter(|(_, f)| matches!(f, Folder::Wanted))
                .map(|(path, _)| path.clone())
                .collect();
            wanted.sort();
            for path in wanted {
                let seq = self.next;
                self.next += 1;
                browse
                    .folders
                    .insert(path.clone(), Folder::Loading(Job { seq, ticket: None }));
                let params = crate::params(RepoTreeParams {
                    rev: rev.clone(),
                    path,
                });
                out.push(Want {
                    command: TREE,
                    params,
                    seq,
                });
            }
        }
        if let Some(file) = &mut self.file
            && file.doc.is_none()
            && file.job.is_none()
        {
            let seq = self.next;
            self.next += 1;
            file.job = Some(Job { seq, ticket: None });
            let params = crate::params(FileShowParams {
                rev: file.rev.to_string(),
                path: file.path.clone(),
                max_bytes: None,
            });
            out.push(Want {
                command: SHOW,
                params,
                seq,
            });
        }
        out
    }

    /// Notes the ticket of request `seq`, to cancel it if it is replaced.
    pub fn sent(&mut self, seq: u64, ticket: Ticket) {
        if let Some(browse) = &mut self.browse {
            for folder in browse.folders.values_mut() {
                if let Folder::Loading(job) = folder
                    && job.seq == seq
                {
                    job.ticket = Some(ticket);
                }
            }
        }
        if let Some(job) = self.file.as_mut().and_then(|f| f.job.as_mut())
            && job.seq == seq
        {
            job.ticket = Some(ticket);
        }
    }

    /// The tickets of the requests replaced or closed since the last call.
    pub fn take_cancel(&mut self) -> Vec<Ticket> {
        std::mem::take(&mut self.cancel)
    }

    /// The answer to request `seq`: kept only if it is one in flight; returns `false` if it was
    /// discarded.
    pub fn receive(&mut self, seq: u64, result: Result<serde_json::Value, String>) -> bool {
        if let Some(file) = &mut self.file
            && file.job.is_some_and(|j| j.seq == seq)
        {
            file.job = None;
            let doc = result
                .and_then(|value| crate::decode::<FileContent>(SHOW, value))
                .map(FileDoc::new);
            file.doc = Some(doc);
            return true;
        }
        let Some(browse) = &mut self.browse else {
            return false;
        };
        let Some(path) = browse
            .folders
            .iter()
            .find(|(_, f)| matches!(f, Folder::Loading(job) if job.seq == seq))
            .map(|(path, _)| path.clone())
        else {
            return false;
        };
        let folder = match result.and_then(|value| crate::decode::<RepoTreeResult>(TREE, value)) {
            Ok(answer) => Folder::Ready(answer.entries),
            Err(e) => Folder::Failed(e),
        };
        browse.folders.insert(path, folder);
        browse.rebuild();
        true
    }
}

impl Tab {
    pub(crate) fn apply_tree(&mut self, action: Action) {
        let Some(repo) = &mut self.repo else {
            return;
        };
        match action {
            Action::Browse(rev) => {
                repo.diff.close();
                repo.tree.open(rev);
            }
            Action::Changes => repo.tree.close(),
            Action::Toggle(path) => repo.tree.toggle(path),
            Action::Open(path) => {
                repo.file.close();
                repo.diff.close();
                repo.tree.open_file(path);
            }
            Action::CloseFile => repo.tree.close_file(),
            Action::RetryFolder(folder) => repo.tree.retry_folder(folder),
            Action::RetryFile => repo.tree.retry_file(),
        }
    }

    /// Closes the tree when the details panel shows another commit (or the stage area).
    pub(crate) fn close_stale_tree(&mut self) {
        let Some(repo) = &mut self.repo else {
            return;
        };
        let Some(rev) = repo.tree.browse().map(|b| b.rev) else {
            return;
        };
        let shown = repo.shown_commit().filter(|_| !repo.worktree_selected);
        if shown != Some(rev) || repo.compare.view().is_some() {
            repo.tree.close();
        }
    }

    /// Cancels the replaced requests and sends the folders and the file asked for.
    pub(crate) fn request_tree(&mut self) {
        let generation = self.generation;
        let Some(repo) = &mut self.repo else {
            return;
        };
        let cancel = repo.tree.take_cancel();
        let wants = repo.tree.want();
        for ticket in cancel {
            self.executor.cancel(ticket);
        }
        for want in wants {
            let ticket = self.executor.submit(want.command, want.params);
            self.pending
                .insert(ticket, Request::Tree(generation, want.seq));
            if let Some(repo) = &mut self.repo {
                repo.tree.sent(want.seq, ticket);
            }
        }
    }

    pub(crate) fn receive_tree(&mut self, generation: u64, seq: u64, done: crate::Done) {
        crate::log_failure(&done);
        if let Some(repo) = self.current(generation) {
            repo.tree.receive(seq, done.result);
        }
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
