//! The backup refs under [`BACKUP_PREFIX`] as a list (`backup.list`) and their removal
//! (`backup.delete`), S68 (`impl-docs/git/backup.md`).
//!
//! Every backup the app writes is named `refs/project/backup/<kind>-<seconds>-<nanoseconds>`
//! (with a `-<n>` suffix if the name was taken) by the `CliBackend`, `<kind>-<n>` by the
//! `MemoryBackend`: the kind and, when there, the time come from the name
//! ([`parse_backup_name`]); a name that does not follow the pattern is [`BackupKind::Other`].

use super::{BACKUP_PREFIX, valid_ref_name};
use project_domain::Oid;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What saved a backup, from the start of its name (`refs/project/backup/<kind>-...`).
///
/// JSON: the name prefix itself (`"amend"`, `"push-delete"`, `"cherry-pick-abort"`, ...),
/// `"other"` for a name the app does not write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackupKind {
    /// `commit.create` with `amend`: the rewritten commit.
    Amend,
    /// `edit.undo` (and the rollbacks of `remote.rename`, `worktree.add`): commits no ref holds
    /// any more.
    Undo,
    /// `edit.redo` (and the redo of `stash.push`, which drops the stash): as `undo`.
    Redo,
    /// `index.stage`, `index.unstage` (also by lines), `branch.reset` mixed: the staged
    /// versions found only in the index (a commit whose parent is HEAD).
    Index,
    /// `worktree.discard`, `worktree.discard_lines`: the discarded worktree (`git stash create`
    /// commit, or a commit with the raw bytes on top of it, or the old file).
    Discard,
    /// `worktree.clean`: the deleted untracked files.
    Clean,
    /// `worktree.ignore`: the ignore file before the change.
    Ignore,
    /// `branch.reset` hard: the local changes (`git stash create` commit or raw bytes on it).
    Reset,
    /// `stash.drop`, `stash.pop`: the stash commit.
    Stash,
    /// `remote.pull`: the branch before the pull.
    Pull,
    /// `remote.push` with force: the remote-tracking branch before the force.
    Push,
    /// `remote.delete_branch`, `remote.delete_tag`: the deleted remote ref.
    PushDelete,
    /// `remote.fetch` with prune: the pruned remote-tracking branches.
    Prune,
    /// `merge.start`: the branch before the merge.
    Merge,
    /// `merge.abort`: index and worktree before the abort.
    MergeAbort,
    /// `commit.cherry_pick`: the branch before it.
    CherryPick,
    /// `cherry_pick.abort`: index and worktree before the abort.
    CherryPickAbort,
    /// `commit.revert`: the branch before it.
    Revert,
    /// `revert.abort`: index and worktree before the abort.
    RevertAbort,
    /// `rebase.start`: the branch before the rebase.
    Rebase,
    /// `rebase.abort`: index and worktree before the abort.
    RebaseAbort,
    /// `conflict.resolve`: the worktree file before the resolution.
    Conflict,
    /// `branch.checkout`, `commit.checkout`: a detached HEAD left with commits of its own.
    Detached,
    /// `branch.delete`: the deleted branch.
    Delete,
    /// `tag.delete`: the deleted tag (its object: a tag object for an annotated tag).
    TagDelete,
    /// `remote.remove`: the remote-tracking branches removed with it.
    Remote,
    /// `worktree.remove`: the detached HEAD of the removed worktree.
    Worktree,
    /// `submodule.update`: the HEAD of a submodule (written in the submodule's repository).
    Submodule,
    /// A name the app does not write.
    Other,
}

impl BackupKind {
    /// Every kind the app writes, in no particular order ([`BackupKind::Other`] excluded).
    pub const KNOWN: [BackupKind; 28] = [
        BackupKind::Amend,
        BackupKind::Undo,
        BackupKind::Redo,
        BackupKind::Index,
        BackupKind::Discard,
        BackupKind::Clean,
        BackupKind::Ignore,
        BackupKind::Reset,
        BackupKind::Stash,
        BackupKind::Pull,
        BackupKind::Push,
        BackupKind::PushDelete,
        BackupKind::Prune,
        BackupKind::Merge,
        BackupKind::MergeAbort,
        BackupKind::CherryPick,
        BackupKind::CherryPickAbort,
        BackupKind::Revert,
        BackupKind::RevertAbort,
        BackupKind::Rebase,
        BackupKind::RebaseAbort,
        BackupKind::Conflict,
        BackupKind::Detached,
        BackupKind::Delete,
        BackupKind::TagDelete,
        BackupKind::Remote,
        BackupKind::Worktree,
        BackupKind::Submodule,
    ];

    /// The name prefix (`push-delete`), the same as the JSON value.
    pub fn as_str(self) -> &'static str {
        match self {
            BackupKind::Amend => "amend",
            BackupKind::Undo => "undo",
            BackupKind::Redo => "redo",
            BackupKind::Index => "index",
            BackupKind::Discard => "discard",
            BackupKind::Clean => "clean",
            BackupKind::Ignore => "ignore",
            BackupKind::Reset => "reset",
            BackupKind::Stash => "stash",
            BackupKind::Pull => "pull",
            BackupKind::Push => "push",
            BackupKind::PushDelete => "push-delete",
            BackupKind::Prune => "prune",
            BackupKind::Merge => "merge",
            BackupKind::MergeAbort => "merge-abort",
            BackupKind::CherryPick => "cherry-pick",
            BackupKind::CherryPickAbort => "cherry-pick-abort",
            BackupKind::Revert => "revert",
            BackupKind::RevertAbort => "revert-abort",
            BackupKind::Rebase => "rebase",
            BackupKind::RebaseAbort => "rebase-abort",
            BackupKind::Conflict => "conflict",
            BackupKind::Detached => "detached",
            BackupKind::Delete => "delete",
            BackupKind::TagDelete => "tag-delete",
            BackupKind::Remote => "remote",
            BackupKind::Worktree => "worktree",
            BackupKind::Submodule => "submodule",
            BackupKind::Other => "other",
        }
    }
}

/// The kind and, if the name has it, the creation time (Unix seconds) of the backup `name`
/// (full ref name). `<kind>-<rest>` with `<rest>` starting with a digit: this tells
/// `push-<n>` from `push-delete-<n>` without depending on the order of the kinds. The time is
/// read only from the `CliBackend` pattern `<seconds>-<9 digits>[-<n>]`.
pub fn parse_backup_name(name: &str) -> (BackupKind, Option<i64>) {
    let Some(rest) = name.strip_prefix(BACKUP_PREFIX) else {
        return (BackupKind::Other, None);
    };
    let kind = BackupKind::KNOWN.into_iter().find(|k| {
        rest.strip_prefix(k.as_str())
            .and_then(|r| r.strip_prefix('-'))
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
    });
    let Some(kind) = kind else {
        return (BackupKind::Other, None);
    };
    let tail = &rest[kind.as_str().len() + 1..];
    let mut parts = tail.split('-');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let time = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(secs), Some(nanos), suffix, None)
            if digits(secs) && nanos.len() == 9 && digits(nanos) && suffix.is_none_or(digits) =>
        {
            secs.parse().ok()
        }
        _ => None,
    };
    (kind, time)
}

/// True if `name` is a backup ref `backup.delete` may remove: a full ref name git accepts
/// ([`valid_ref_name`]: no `..`, no empty or `.` components...) under [`BACKUP_PREFIX`], with
/// something after it.
pub fn is_backup_ref(name: &str) -> bool {
    name.len() > BACKUP_PREFIX.len() && name.starts_with(BACKUP_PREFIX) && valid_ref_name(name)
}

/// A backup ref, as `backup.list` returns it.
///
/// JSON: `{"ref", "id", "kind", "created", "subject", "held_elsewhere", "in_journal",
/// "in_operation", "stash_like"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    /// The full ref name (`refs/project/backup/amend-1712345678-000000001`).
    #[serde(rename = "ref")]
    pub name: String,
    /// The object the ref points to (a commit; for `tag-delete` of an annotated tag, the tag
    /// object). Repeated in `backup.delete` as the value seen.
    pub id: Oid,
    /// What saved it, from the name.
    pub kind: BackupKind,
    /// When it was saved (Unix seconds): the time in the name, otherwise the date of the
    /// commit (or tag).
    pub created: i64,
    /// The subject of the commit (or tag).
    pub subject: String,
    /// The commit is reachable from a local branch, a tag or a remote-tracking branch (`git
    /// rev-list <id> --not --branches --tags --remotes` does not print it): deleting the
    /// backup does not make it unreachable. A stash, another backup or HEAD do not count
    /// (§7: they are volatile). A remote-tracking branch is volatile too (a fetch moves it),
    /// but it is what the user sees as "already on a branch". A tag object (annotated tag) is
    /// held only by a tag that points to that same tag object: its message and signature are
    /// not in the commit.
    pub held_elsewhere: bool,
    /// An entry of the session journal names it (`edit.undo`/`edit.redo` may still need it):
    /// `backup.delete` refuses it.
    pub in_journal: bool,
    /// The operation in progress names it (the record of a rebase or of a squash merge the app
    /// started and that stopped): `rebase.continue`/`merge.continue` will put it in the
    /// journal, and an unexpected result sends the user to it. `backup.delete` refuses it.
    #[serde(default)]
    pub in_operation: bool,
    /// The commit has the shape of a stash (`git stash create`: parents HEAD and the index
    /// commit, whose only parent is HEAD, and optionally a third parent without parents with
    /// the untracked files): `stash.apply {"rev": id}` can apply it.
    pub stash_like: bool,
}

impl BackupInfo {
    /// The entry for ref `name` on `id`, with `date` (commit or tag date) used if the name has
    /// no time; `in_journal` and `in_operation` are filled in by the command.
    pub fn new(
        name: String,
        id: Oid,
        date: i64,
        subject: String,
        held_elsewhere: bool,
        stash_like: bool,
    ) -> Self {
        let (kind, time) = parse_backup_name(&name);
        Self {
            name,
            id,
            kind,
            created: time.unwrap_or(date),
            subject,
            held_elsewhere,
            in_journal: false,
            in_operation: false,
            stash_like,
        }
    }
}

/// Newest first; the same time by name, so the order is stable.
pub fn sort_backups(list: &mut [BackupInfo]) {
    list.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.name.cmp(&b.name)));
}

/// A backup to delete with the value it must still have ([`crate::GitRefs::delete_backups`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupRef {
    /// The full ref name, under `refs/project/backup/`.
    #[serde(rename = "ref")]
    pub name: String,
    /// The full id the ref had when it was listed.
    pub id: String,
}

/// True if a commit with parents `parents` has the shape `git stash create` gives, read with
/// `commit_of` (parents and subject of a commit): two or three parents; the second (the index)
/// with the first (HEAD) as its only parent and git's subject `index on <branch>: ...`; the
/// third (untracked files), if there, without parents and with the subject `untracked files on
/// ...`. The subjects tell a stash from a merge of a one-commit branch, which has the same
/// parents.
pub fn stash_shaped(
    parents: &[Oid],
    commit_of: impl Fn(&Oid) -> Option<(Vec<Oid>, String)>,
) -> bool {
    match parents {
        [head, index, rest @ ..] if rest.len() <= 1 => {
            commit_of(index)
                .is_some_and(|(p, subject)| p == [*head] && subject.starts_with("index on "))
                && rest.first().is_none_or(|untracked| {
                    commit_of(untracked).is_some_and(|(p, subject)| {
                        p.is_empty() && subject.starts_with("untracked files on ")
                    })
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_times_come_from_the_name() {
        let cases = [
            (
                "refs/project/backup/amend-1712345678-000000001",
                BackupKind::Amend,
                Some(1_712_345_678),
            ),
            (
                "refs/project/backup/push-delete-1712345678-123456789-2",
                BackupKind::PushDelete,
                Some(1_712_345_678),
            ),
            (
                "refs/project/backup/push-1712345678-123456789",
                BackupKind::Push,
                Some(1_712_345_678),
            ),
            (
                "refs/project/backup/cherry-pick-abort-5-000000000",
                BackupKind::CherryPickAbort,
                Some(5),
            ),
            (
                "refs/project/backup/tag-delete-7",
                BackupKind::TagDelete,
                None,
            ),
            ("refs/project/backup/delete-3", BackupKind::Delete, None),
            ("refs/project/backup/index-12-34", BackupKind::Index, None),
            ("refs/project/backup/mine", BackupKind::Other, None),
            ("refs/project/backup/amend-x", BackupKind::Other, None),
            ("refs/project/backup/amend", BackupKind::Other, None),
            ("refs/heads/amend-1", BackupKind::Other, None),
            ("refs/project/backup/foo/amend-1", BackupKind::Other, None),
        ];
        for (name, kind, time) in cases {
            assert_eq!(parse_backup_name(name), (kind, time), "{name}");
        }
        for kind in BackupKind::KNOWN {
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, kind.as_str());
            let name = format!("{BACKUP_PREFIX}{}-1-000000000", kind.as_str());
            assert_eq!(parse_backup_name(&name), (kind, Some(1)));
        }
    }

    #[test]
    fn only_valid_names_under_the_prefix_are_backups() {
        assert!(is_backup_ref("refs/project/backup/amend-1"));
        assert!(is_backup_ref("refs/project/backup/mine/x"));
        for name in [
            "refs/project/backup/",
            "refs/project/backup/../heads/main",
            "refs/project/backup/a/../../heads/main",
            "refs/heads/main",
            "amend-1",
            "refs/project/backupx",
            "refs/project/backup/a b",
            "refs/project/backup/.hidden",
            "refs/project/backup/x.lock",
            "refs/project/backup//x",
            "refs/project/backup/x@{1}",
        ] {
            assert!(!is_backup_ref(name), "{name}");
        }
    }

    #[test]
    fn stash_shape() {
        let id = |n: u8| Oid::from_bytes([n; Oid::LEN]);
        let (head, index, untracked) = (id(1), id(2), id(3));
        let parents = |o: &Oid| match o {
            o if *o == index => Some((vec![head], "index on main: 1234567 x".to_owned())),
            o if *o == untracked => Some((vec![], "untracked files on main: 1234567 x".to_owned())),
            o if *o == id(6) => Some((vec![head], "Merged commit".to_owned())),
            _ => Some((vec![id(9)], "index on x".to_owned())),
        };
        assert!(stash_shaped(&[head, index], parents));
        assert!(stash_shaped(&[head, index, untracked], parents));
        assert!(!stash_shaped(&[head], parents));
        assert!(!stash_shaped(&[head, id(4)], parents));
        assert!(!stash_shaped(&[head, index, id(4)], parents));
        assert!(!stash_shaped(&[head, index, untracked, id(5)], parents));
        // A merge of a one-commit branch: the parents of a stash, not the subjects.
        assert!(!stash_shaped(&[head, id(6)], parents));
    }
}
