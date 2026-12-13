//! Files at a revision (S69): `repo.tree`, `file.show` (reads) and `file.restore` (write). The
//! types and checks shared by the backends are in `git/tree.rs`; contract in
//! `impl-docs/git/reading.md` ("Files at a revision") and `impl-docs/git/discard.md`
//! ("Restoring a file from a revision").

use super::{Out, check_path, reread, to_json};
use crate::{
    DEFAULT_SHOW_BYTES, EngineError, FileContent, GitBackend, MAX_SHOW_BYTES, Message, Session,
    TreeEntry, TreeKind, not_a_file, restore_confirm, sort_tree, tree_missing, tree_not_a_folder,
};
use project_domain::{Oid, RepoPath, Status};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The commit `rev` names, or [`EngineError::UnknownRev`].
fn commit(repo: &dyn GitBackend, rev: &str) -> Result<Oid, EngineError> {
    repo.commit_id(rev)?
        .ok_or_else(|| EngineError::UnknownRev(rev.to_owned()))
}

/// Parameters of `repo.tree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepoTreeParams {
    /// The commit (any rev).
    pub rev: String,
    /// A folder at `rev`; without: the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RepoPath>,
}

/// Result of `repo.tree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTreeResult {
    /// The commit `rev` resolved to.
    pub rev: Oid,
    /// The folder listed; `null` for the root.
    pub path: Option<RepoPath>,
    /// Its entries (one level), folders first, then by name byte by byte.
    pub entries: Vec<TreeEntry>,
}

/// The entries of one folder of commit `rev` (`git ls-tree --long`, one level per call).
/// Errors: `rev` not a commit → [`EngineError::UnknownRev`]; `path` missing at `rev` or not a
/// folder → [`EngineError::InvalidParams`].
///
/// Result: [`RepoTreeResult`].
pub(super) fn repo_tree(s: &mut Session, RepoTreeParams { rev, path }: RepoTreeParams) -> Out {
    const ID: &str = "repo.tree";
    let path = path.map(|p| check_path(ID, p)).transpose()?;
    let repo = s.repo()?;
    let rev = commit(repo, &rev)?;
    if let Some(path) = &path {
        match repo.tree_entry(&rev, path)? {
            None => return Err(tree_missing(ID, path, &rev)),
            Some(e) if e.kind != TreeKind::Dir => return Err(tree_not_a_folder(path, &rev)),
            Some(_) => {}
        }
    }
    let mut entries = repo.tree(&rev, path.as_ref())?;
    sort_tree(&mut entries);
    Ok(to_json(RepoTreeResult { rev, path, entries }))
}

/// Parameters of `file.show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileShowParams {
    /// The commit (any rev).
    pub rev: String,
    /// A file (or link) at `rev`.
    pub path: RepoPath,
    /// At most this many bytes of content (default 1 MiB, at most 16 MiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
}

/// The content of a file at commit `rev`, as stored (`git cat-file`: no smudge filter, no
/// textconv, no line-ending conversion, no Git LFS download), at most `max_bytes` of it.
/// Errors: `rev` not a commit → [`EngineError::UnknownRev`]; `path` missing, a folder or a
/// submodule at `rev`, `max_bytes` above 16 MiB → [`EngineError::InvalidParams`].
///
/// Result: [`FileContent`].
pub(super) fn file_show(
    s: &mut Session,
    FileShowParams {
        rev,
        path,
        max_bytes,
    }: FileShowParams,
) -> Out {
    const ID: &str = "file.show";
    let path = check_path(ID, path)?;
    let max_bytes = max_bytes.unwrap_or(DEFAULT_SHOW_BYTES);
    if max_bytes > MAX_SHOW_BYTES {
        return Err(EngineError::InvalidParams {
            id: ID,
            reason: msg!(
                "engine-file-show-too-large",
                max = MAX_SHOW_BYTES,
                value = max_bytes
            ),
        });
    }
    let repo = s.repo()?;
    let rev = commit(repo, &rev)?;
    let entry = repo
        .tree_entry(&rev, &path)?
        .ok_or_else(|| tree_missing(ID, &path, &rev))?;
    if !matches!(entry.kind, TreeKind::File | TreeKind::Symlink) {
        return Err(not_a_file(ID, &entry, &rev));
    }
    // One byte more than asked, to know whether the blob goes on without trusting `size`.
    let head = repo.blob_head(&entry.oid, max_bytes.saturating_add(1))?;
    Ok(to_json(FileContent::new(rev, &entry, &head, max_bytes)))
}

/// Parameters of `file.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileRestoreParams {
    /// The file (or link) to write back.
    pub path: RepoPath,
    /// The commit whose version is written (any rev).
    pub rev: String,
    /// Always required.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
}

/// Result of `file.restore`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRestoreResult {
    pub path: RepoPath,
    /// The commit `rev` resolved to.
    pub rev: Oid,
    /// The mode and blob written (as they are at `rev`).
    pub mode: u32,
    pub oid: Oid,
    /// What was at the path before: `absent`, `clean`, `modified` or `untracked`.
    pub local: crate::LocalState,
    /// The backup ref with the file as it was (`modified`, `untracked`); `null` otherwise.
    pub backup: Option<String>,
    /// Something not as expected after writing (usually empty).
    pub warnings: Vec<Message>,
    /// The status re-read after the restore; `null` if it could not be re-read (see
    /// `status_error`): the restore is done anyway.
    pub status: Option<Status>,
    /// Why the status could not be re-read; absent when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_error: Option<String>,
}

/// Writes the file `path` as it is at commit `rev` in the **worktree only** (the index is not
/// touched: the user stages it), with the checkout filters. Refused (before the confirmation,
/// nothing written): `path` missing at `rev`, a folder or a submodule there, an unmerged path,
/// a submodule at the path, an operation in progress, and on the `CliBackend` a path flagged
/// `--assume-unchanged`/`--skip-worktree` or something that is not a real folder on the way.
/// Needs `"confirm": true`: without it, [`EngineError::ConfirmRequired`] saying whether local
/// changes (or an untracked file) will be saved in a backup. Not in the journal (no ref
/// moves); the backup is in the result.
///
/// Result: [`FileRestoreResult`].
pub(super) fn file_restore(
    s: &mut Session,
    FileRestoreParams { path, rev, confirm }: FileRestoreParams,
) -> Out {
    const ID: &str = "file.restore";
    let path = check_path(ID, path)?;
    crate::check_restore_path(&path)?;
    let repo = s.repo_mut()?;
    let rev = commit(&*repo, &rev)?;
    let plan = repo.restore_file_plan(&path, &rev)?;
    if !confirm {
        return Err(EngineError::ConfirmRequired {
            command: ID,
            reason: restore_confirm(&plan),
            expected: None,
        });
    }
    let outcome = repo.restore_file(&plan)?;
    let (status, status_error) = reread(repo.status());
    let plan = outcome.plan;
    Ok(to_json(FileRestoreResult {
        path: plan.path,
        rev: plan.rev,
        mode: plan.mode,
        oid: plan.oid,
        local: plan.local,
        backup: outcome.backup,
        warnings: outcome.warnings,
        status,
        status_error,
    }))
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
