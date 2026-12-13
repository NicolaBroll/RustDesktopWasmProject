//! Files at a revision (S69): `repo.tree`, `file.show` and `file.restore`. The types and the
//! checks shared by the backends; contract in `impl-docs/git/reading.md` ("Files at a
//! revision") and `impl-docs/git/discard.md` ("Restoring a file from a revision").
//!
//! The backends only list tree entries ([`GitRead::tree_entry`](super::GitRead::tree_entry),
//! [`GitRead::tree`](super::GitRead::tree)), read the head of a blob
//! ([`GitRead::blob_head`](super::GitRead::blob_head)) and restore one file
//! ([`GitIndex::restore_file`](super::GitIndex::restore_file)); what an entry means (a folder, a
//! submodule, binary content, a Git LFS pointer) is decided here, the same for every backend.

use super::check_no_operation;
use crate::{EngineError, Message};
use project_domain::{EntryKind, Oid, RepoPath, Status};
use serde::{Deserialize, Serialize};

/// `file.show` without `max_bytes`: 1 MiB.
pub const DEFAULT_SHOW_BYTES: u64 = 1 << 20;
/// The largest `max_bytes` of `file.show`: 16 MiB (more is refused, the text would not be
/// shown anyway and the whole of it travels as JSON).
pub const MAX_SHOW_BYTES: u64 = 16 << 20;
/// git's own binary check reads this many bytes (`buffer_is_binary`, the one `git diff` uses).
const BINARY_PROBE: usize = 8000;
/// A Git LFS pointer is never larger than this (the git-lfs specification).
const LFS_POINTER_MAX: u64 = 1024;
const LFS_POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/v1\n";

/// What a tree entry is, from its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeKind {
    /// A regular file (`100644`, `100755`).
    File,
    /// A folder (`040000`).
    Dir,
    /// A symbolic link (`120000`): its blob is the target.
    Symlink,
    /// A submodule (`160000`): its id is a commit of another repository.
    Submodule,
}

impl TreeKind {
    /// The kind of the mode `mode`; `None` for a mode git does not write.
    pub fn from_mode(mode: u32) -> Option<Self> {
        match mode & 0o170000 {
            0o100000 => Some(Self::File),
            0o040000 => Some(Self::Dir),
            0o120000 => Some(Self::Symlink),
            0o160000 => Some(Self::Submodule),
            _ => None,
        }
    }
}

/// An entry of a tree at a revision (`git ls-tree --long`).
///
/// JSON: `{"name", "path", "kind": "file" | "dir" | "symlink" | "submodule", "mode", "oid",
/// "size"?}`; `name` and `path` are bytes (a string if UTF-8, otherwise a byte array, as
/// every [`RepoPath`]); `size` only for files and links (the blob's size in bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    /// The last component of `path`.
    pub name: RepoPath,
    /// From the root of the repository.
    pub path: RepoPath,
    pub kind: TreeKind,
    pub mode: u32,
    /// The blob, tree or (submodule) commit.
    pub oid: Oid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl TreeEntry {
    /// The entry `path` with `mode`, `oid` and `size` (the name is the last component).
    pub fn new(path: RepoPath, mode: u32, oid: Oid, size: Option<u64>) -> Option<Self> {
        let kind = TreeKind::from_mode(mode)?;
        Some(Self {
            name: RepoPath::from_bytes(path.file_name()),
            path,
            kind,
            mode,
            oid,
            size: size.filter(|_| matches!(kind, TreeKind::File | TreeKind::Symlink)),
        })
    }
}

/// Folders first, then the rest; by name byte by byte inside each group.
pub fn sort_tree(entries: &mut [TreeEntry]) {
    entries.sort_by(|a, b| {
        (a.kind != TreeKind::Dir, a.name.as_bytes())
            .cmp(&(b.kind != TreeKind::Dir, b.name.as_bytes()))
    });
}

/// `repo.tree` / `file.show` / `file.restore` of a path that does not exist at `rev`.
pub fn tree_missing(id: &'static str, path: &RepoPath, rev: &Oid) -> EngineError {
    EngineError::InvalidParams {
        id,
        reason: msg!("engine-file-missing-at", path = path, rev = rev),
    }
}

/// `repo.tree` of a path that is not a folder at `rev`.
pub fn tree_not_a_folder(path: &RepoPath, rev: &Oid) -> EngineError {
    EngineError::InvalidParams {
        id: "repo.tree",
        reason: msg!("engine-file-not-a-folder", path = path, rev = rev),
    }
}

/// `file.show` / `file.restore` of a folder or a submodule at `rev`.
pub fn not_a_file(id: &'static str, entry: &TreeEntry, rev: &Oid) -> EngineError {
    let kind = match entry.kind {
        TreeKind::Dir => "dir",
        _ => "submodule",
    };
    EngineError::InvalidParams {
        id,
        reason: msg!(
            "engine-file-not-a-file",
            path = entry.path,
            rev = rev,
            kind = kind
        ),
    }
}

/// The file `file.show` returns.
///
/// JSON: `{"path", "rev", "mode", "oid", "size", "binary", "truncated", "text"?, "lossy"?,
/// "lfs_pointer"?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub path: RepoPath,
    /// The commit `rev` resolved to.
    pub rev: Oid,
    /// `100644`, `100755` or `120000` (a link: the text is its target).
    pub mode: u32,
    /// The blob.
    pub oid: Oid,
    /// The size of the whole blob, in bytes.
    pub size: u64,
    /// A NUL byte in the first 8000 bytes (git's own check): no `text`.
    pub binary: bool,
    /// The blob is larger than `max_bytes`: `text` has only its start.
    pub truncated: bool,
    /// The content as stored in git (no smudge filter, no textconv, no line-ending conversion);
    /// absent for a binary file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The content is not valid UTF-8: in `text` the invalid bytes are `U+FFFD`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lossy: bool,
    /// The blob is a Git LFS pointer (`text` is the pointer, not the file: nothing is
    /// downloaded).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lfs_pointer: bool,
}

impl FileContent {
    /// The answer for `entry` (a file or a link at `rev`) whose blob starts with `head`, read
    /// with a limit of `max_bytes` (`head` is at most that long).
    pub fn new(rev: Oid, entry: &TreeEntry, head: &[u8], max_bytes: u64) -> Self {
        let size = entry.size.unwrap_or(head.len() as u64);
        let truncated = size > max_bytes || head.len() as u64 > max_bytes;
        let head = &head[..head
            .len()
            .min(usize::try_from(max_bytes).unwrap_or(usize::MAX))];
        let binary = is_binary(head);
        let lfs_pointer = !binary && !truncated && is_lfs_pointer(head);
        let (text, lossy) = if binary {
            (None, false)
        } else {
            let (text, lossy) = decode(head, truncated);
            (Some(text), lossy)
        };
        Self {
            path: entry.path.clone(),
            rev,
            mode: entry.mode,
            oid: entry.oid,
            size,
            binary,
            truncated,
            text,
            lossy,
            lfs_pointer,
        }
    }
}

/// Binary for git: a NUL in the first 8000 bytes.
pub fn is_binary(content: &[u8]) -> bool {
    content.iter().take(BINARY_PROBE).any(|&b| b == 0)
}

/// A Git LFS pointer: small, starting with the version line, with an `oid sha256:` and a
/// `size` line.
pub fn is_lfs_pointer(content: &[u8]) -> bool {
    content.len() as u64 <= LFS_POINTER_MAX
        && content.starts_with(LFS_POINTER_START)
        && content
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(b"oid sha256:"))
        && content
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(b"size "))
}

/// The text of `bytes` and whether bytes were replaced. A truncated blob may end in the middle
/// of a UTF-8 character: those last bytes are dropped instead of becoming `U+FFFD`.
fn decode(bytes: &[u8], truncated: bool) -> (String, bool) {
    let bytes = match std::str::from_utf8(bytes) {
        Ok(text) => return (text.to_owned(), false),
        Err(e) if truncated && e.error_len().is_none() => &bytes[..e.valid_up_to()],
        Err(_) => bytes,
    };
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), false),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

/// What is at the path in the worktree before `file.restore`, which decides the backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalState {
    /// Nothing (deleted, or never there): nothing to save.
    Absent,
    /// A tracked file with no change against the index and HEAD, whose bytes are exactly
    /// those git would write back: it is in HEAD, nothing to save.
    Clean,
    /// A tracked file with local changes (staged or not): saved in a backup first.
    Modified,
    /// A file that is not in the index (untracked or ignored): saved in a backup first.
    Untracked,
}

impl LocalState {
    /// A backup is saved before writing.
    pub fn needs_backup(self) -> bool {
        matches!(self, Self::Modified | Self::Untracked)
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Clean => "clean",
            Self::Modified => "modified",
            Self::Untracked => "untracked",
        }
    }
}

/// What `file.restore` will do: write the blob `oid` with `mode` (the file at `rev`) to
/// `path`, which is `local` now.
///
/// JSON: `{"path", "rev", "mode", "oid", "local": "absent" | "clean" | "modified" |
/// "untracked"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRestorePlan {
    pub path: RepoPath,
    pub rev: Oid,
    pub mode: u32,
    pub oid: Oid,
    pub local: LocalState,
}

/// Outcome of [`GitIndex::restore_file`](super::GitIndex::restore_file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRestoreOutcome {
    /// The plan carried out.
    pub plan: FileRestorePlan,
    /// The backup ref (`refs/project/backup/discard-...`, a commit whose tree has only the file
    /// with its exact bytes and mode) when `local` needed one.
    pub backup: Option<String>,
    /// Something not as expected after writing (the file on disk is not what git should have
    /// written, the index entry changed).
    pub warnings: Vec<Message>,
}

/// `file.restore` writes with the file system itself (not through `git restore`, which has
/// git's own `verify_path` checks), with a path that comes from a tree a crafted commit may
/// hold. Refused, on every platform (a repository is shared between systems):
///
/// - a component that is a `.git` folder under NTFS or HFS+ rules (`is_ntfs_dotgit`,
///   `is_hfs_dotgit`, ports of git's checks of the same names): `.git` in any case, with
///   trailing dots or spaces, as the 8.3 short name `git~1`, followed by `:` (an NTFS stream,
///   `.git::$INDEX_ALLOCATION`), or with Unicode code points HFS+ ignores (`.g\u{200C}it`);
///   a crafted commit could otherwise overwrite the repository's configuration or hooks;
/// - a component with a backslash or a control character (U+0000 to U+001F, U+007F): on
///   Windows `\` separates folders (`..\..\x` would leave the repository);
/// - on Windows also a `:` (a drive, `C:\x`, or an alternate data stream). Elsewhere `:` is
///   an ordinary character in a file name.
///
/// The `CliBackend` also checks that the path joined to the worktree has only normal
/// components (no root, drive prefix or `..`).
pub fn check_restore_path(path: &RepoPath) -> Result<(), EngineError> {
    let components = || path.as_bytes().split(|&b| b == b'/');
    let reason = if components().any(|c| is_ntfs_dotgit(c) || is_hfs_dotgit(c)) {
        msg!("engine-file-restore-git-dir", path = path)
    } else if components()
        .flatten()
        .any(|&b| b == b'\\' || b < 0x20 || b == 0x7f || (cfg!(windows) && b == b':'))
    {
        msg!("engine-file-restore-bad-name", path = path)
    } else {
        return Ok(());
    };
    Err(EngineError::InvalidParams {
        id: "file.restore",
        reason,
    })
}

/// git's `is_ntfs_dotgit` (`path.c`) on one component: `.git` or `git~1` in any case, followed
/// only by dots and spaces, or by `:` or a separator (`/`, `\`) and anything.
pub fn is_ntfs_dotgit(name: &[u8]) -> bool {
    let rest = if let Some(rest) = name.strip_prefix(b".") {
        match rest.get(..3) {
            Some(g) if g.eq_ignore_ascii_case(b"git") => &rest[3..],
            _ => return false,
        }
    } else {
        match name.get(..5) {
            Some(g) if g[..3].eq_ignore_ascii_case(b"git") && &g[3..] == b"~1" => &name[5..],
            _ => return false,
        }
    };
    for &c in rest {
        match c {
            b'/' | b'\\' | b':' => return true,
            b'.' | b' ' => {}
            _ => return false,
        }
    }
    true
}

/// git's `is_hfs_dotgit` (`utf8.c`) on one component: `.git` in any case once the code points
/// HFS+ ignores are dropped (U+200C to U+200F, U+202A to U+202E, U+206A to U+206F, U+FEFF).
/// Invalid UTF-8 ends the name, as in git.
pub fn is_hfs_dotgit(name: &[u8]) -> bool {
    let mut chars = hfs_chars(name);
    if chars.next() != Some('.') {
        return false;
    }
    for wanted in ['g', 'i', 't'] {
        match chars.next() {
            Some(c) if c.is_ascii() && c.to_ascii_lowercase() == wanted => {}
            _ => return false,
        }
    }
    matches!(chars.next(), None | Some('/'))
}

/// The characters of `name` without those HFS+ ignores; stops at the first invalid UTF-8.
fn hfs_chars(name: &[u8]) -> impl Iterator<Item = char> + '_ {
    let valid = match std::str::from_utf8(name) {
        Ok(text) => text,
        Err(e) => std::str::from_utf8(&name[..e.valid_up_to()]).unwrap_or_default(),
    };
    valid.chars().filter(|c| {
        !matches!(
            u32::from(*c),
            0x200c..=0x200f | 0x202a..=0x202e | 0x206a..=0x206f | 0xfeff
        )
    })
}

/// The source of `file.restore`: the path must not be inside `.git` ([`check_restore_path`])
/// and its entry at `rev` must be a file or a link.
pub fn restore_source(
    path: &RepoPath,
    rev: &Oid,
    entry: Option<TreeEntry>,
) -> Result<TreeEntry, EngineError> {
    check_restore_path(path)?;
    let entry = entry.ok_or_else(|| tree_missing("file.restore", path, rev))?;
    match entry.kind {
        TreeKind::File | TreeKind::Symlink => Ok(entry),
        TreeKind::Dir | TreeKind::Submodule => Err(not_a_file("file.restore", &entry, rev)),
    }
}

/// The refusals of `file.restore` that depend on the worktree, and its [`LocalState`]:
/// an operation in progress, an unmerged path, a submodule at the path (in the index), then
/// `Absent` if nothing is on disk, `Untracked` if the path is not in the index, `Modified` if
/// the status lists it or the bytes on disk are not those git would write from the index
/// (`same_as_index` false), otherwise `Clean`.
pub fn restore_local_state(
    status: &Status,
    path: &RepoPath,
    index_mode: Option<u32>,
    on_disk: bool,
    same_as_index: bool,
) -> Result<LocalState, EngineError> {
    check_no_operation(
        "file.restore",
        msg!("engine-busy-worktree"),
        status.operation,
    )?;
    let entry = status.entries.iter().find(|e| e.path == *path);
    if let Some(entry) = entry {
        match &entry.kind {
            EntryKind::Unmerged(_) => {
                return Err(EngineError::NotAllowed(msg!(
                    "engine-file-restore-unmerged",
                    path = path
                )));
            }
            EntryKind::Ordinary(info)
            | EntryKind::Renamed { info, .. }
            | EntryKind::Copied { info, .. }
                if info.submodule.is_some() =>
            {
                return Err(restore_submodule_here(path));
            }
            _ => {}
        }
    }
    if index_mode.is_some_and(|m| TreeKind::from_mode(m) == Some(TreeKind::Submodule)) {
        return Err(restore_submodule_here(path));
    }
    Ok(if !on_disk {
        LocalState::Absent
    } else if index_mode.is_none() {
        LocalState::Untracked
    } else if entry.is_some() || !same_as_index {
        LocalState::Modified
    } else {
        LocalState::Clean
    })
}

/// `file.restore` where the worktree has a submodule (or a path inside one).
pub fn restore_submodule_here(path: &RepoPath) -> EngineError {
    EngineError::NotAllowed(msg!("engine-file-restore-submodule-here", path = path))
}

/// The confirmation of `file.restore`: what will be written and whether a backup is saved.
pub fn restore_confirm(plan: &FileRestorePlan) -> Message {
    msg!(
        "engine-file-restore-confirm",
        path = plan.path,
        rev = plan.rev.to_string()[..10].to_owned(),
        local = plan.local.selector()
    )
}

/// The plan read by the backend right before writing must be the confirmed one.
pub fn check_same_restore_plan(
    now: &FileRestorePlan,
    confirmed: &FileRestorePlan,
) -> Result<(), EngineError> {
    if now == confirmed {
        return Ok(());
    }
    Err(EngineError::NotAllowed(msg!(
        "engine-file-restore-changed",
        path = now.path,
        confirmed = confirmed.local.selector(),
        now = now.local.selector()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: u64) -> TreeEntry {
        TreeEntry::new(
            "a/b.txt".into(),
            0o100644,
            Oid::from_bytes([1; Oid::LEN]),
            Some(size),
        )
        .unwrap()
    }

    #[test]
    fn git_folders_and_foreign_separators_are_refused() {
        for bad in [
            ".git",
            ".git/config",
            "a/.GIT/hooks/x",
            ".git./x",
            ".git ./x",
            "GIT~1/config",
            "git~1. /x",
            ".git::$INDEX_ALLOCATION/config",
            ".git:stream",
            ".g\u{200c}it/config",
            "\u{feff}.GIT/hooks/pre-commit",
            ".git\u{206f}",
            "..\\..\\AppData\\x.bat",
            "a\\b",
            "tab\there",
            "nl\nx",
            "del\u{7f}",
        ] {
            assert!(check_restore_path(&bad.into()).is_err(), "{bad:?}");
        }
        for good in [
            ".gitignore",
            "a/.github/x",
            "git/x",
            ".git-x",
            "x.git",
            "git~2/x",
            ".gitx",
            "caf\u{e9}.txt",
        ] {
            assert!(check_restore_path(&good.into()).is_ok(), "{good}");
        }
        // `:` is a file name character outside Windows.
        assert_eq!(check_restore_path(&"a:b".into()).is_ok(), !cfg!(windows));
        assert_eq!(check_restore_path(&"C:".into()).is_ok(), !cfg!(windows));
        // Invalid UTF-8 ends the name for HFS+, as in git.
        assert!(is_hfs_dotgit(b".git\xff"));
        assert!(!is_hfs_dotgit(b".gi\xfft"));
        assert!(is_ntfs_dotgit(b"GiT~1"));
        assert!(!is_ntfs_dotgit(b".gitx"));
        assert!(!is_ntfs_dotgit(b"git"));
    }

    #[test]
    fn kinds_sort_and_names() {
        let oid = Oid::from_bytes([2; Oid::LEN]);
        let mut entries: Vec<TreeEntry> = [
            ("z", 0o040000),
            ("b", 0o100755),
            ("a", 0o120000),
            ("c", 0o160000),
            ("m", 0o040000),
        ]
        .into_iter()
        .map(|(p, m)| TreeEntry::new(format!("d/{p}").into(), m, oid, Some(3)).unwrap())
        .collect();
        sort_tree(&mut entries);
        let names: Vec<_> = entries.iter().map(|e| e.name.to_string()).collect();
        assert_eq!(names, ["m", "z", "a", "b", "c"]);
        assert_eq!(entries[0].size, None);
        assert_eq!(entries[2].kind, TreeKind::Symlink);
        assert_eq!(entries[2].size, Some(3));
        assert_eq!(entries[4].kind, TreeKind::Submodule);
        assert_eq!(entries[4].size, None);
        assert_eq!(TreeKind::from_mode(0o100644), Some(TreeKind::File));
        assert_eq!(TreeKind::from_mode(0o020000), None);
    }

    #[test]
    fn content_text_binary_truncated_lossy() {
        let rev = Oid::from_bytes([3; Oid::LEN]);
        let c = FileContent::new(rev, &entry(6), b"hello\n", DEFAULT_SHOW_BYTES);
        assert_eq!(c.text.as_deref(), Some("hello\n"));
        assert!(!c.binary && !c.truncated && !c.lossy && !c.lfs_pointer);

        let c = FileContent::new(rev, &entry(4), b"a\0bc", DEFAULT_SHOW_BYTES);
        assert!(c.binary);
        assert_eq!(c.text, None);

        // "è" is two bytes: cut after the first, the half character is dropped.
        let c = FileContent::new(rev, &entry(10), "abè".as_bytes(), 3);
        assert!(c.truncated && !c.lossy);
        assert_eq!(c.text.as_deref(), Some("ab"));
        assert_eq!(c.size, 10);

        let c = FileContent::new(rev, &entry(4), b"ab\xffc", DEFAULT_SHOW_BYTES);
        assert!(c.lossy && !c.binary);
        assert_eq!(c.text.as_deref(), Some("ab\u{fffd}c"));

        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12\n";
        let c = FileContent::new(
            rev,
            &entry(pointer.len() as u64),
            pointer,
            DEFAULT_SHOW_BYTES,
        );
        assert!(c.lfs_pointer);
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["lfs_pointer"], true);
        assert!(json.get("lossy").is_none());
    }
}
