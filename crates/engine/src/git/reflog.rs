//! The reflog of a ref (`repo.reflog`, S71, `impl-docs/git/reading.md`): the types, the
//! validation of the name, the order in which a short name is looked up, the action read
//! from the reflog message and the assembly of a page, shared by the two backends.

use super::valid_ref_name;
use crate::Message;
use project_domain::Oid;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Entries returned by `repo.reflog` when `limit` is missing.
pub const DEFAULT_REFLOG_LIMIT: usize = 200;

/// What a reflog entry did, read from the start of its message ([`reflog_action`]).
///
/// JSON: kebab-case (`"commit"`, `"cherry-pick"`, ...). The set is stable: a message the app
/// does not recognize is `"other"`, never an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReflogAction {
    /// `commit: ...`, `commit (initial): ...`.
    Commit,
    /// `commit (amend): ...`.
    Amend,
    /// `merge <x>: ...`, `commit (merge): ...`, `project: merge.start: ...`.
    Merge,
    /// `checkout: moving from <a> to <b>` (also `git switch`).
    Checkout,
    /// `reset: moving to <x>`, `project: reset (<mode>) to ...`.
    Reset,
    /// `rebase (start|pick|finish|abort...)`, `rebase -i ...`, `project: rebase.start ...`.
    Rebase,
    /// `pull: ...`, `pull --rebase (...)`, `initial pull`, `project: remote.pull ...`.
    Pull,
    /// `cherry-pick: ...`, `project: commit.cherry_pick: ...`.
    CherryPick,
    /// `revert: ...`, `project: commit.revert: ...`.
    Revert,
    /// `branch: Created from ...`, `Branch: renamed ...`, `project: branch.create ...`.
    Branch,
    /// `clone: from <url>`.
    Clone,
    /// `fetch ...` (the remote branches).
    Fetch,
    /// `update by push` (the remote branches).
    Push,
    /// An entry of `refs/stash` (`WIP on <branch>: ...`, `On <branch>: ...`).
    Stash,
    /// `project: undo ...`: `edit.undo` of the app.
    Undo,
    /// `project: redo ...`: `edit.redo` of the app.
    Redo,
    /// Anything else (`update-ref -m` by hand, other tools, an empty message).
    Other,
}

/// The action of the reflog entry of `refname` (full name or `HEAD`) with `message`.
///
/// The app's own entries start with `project: ` followed by the command id or a word
/// (`project: merge.start: Fast-forward`, `project: reset (hard) to ...`, `project: undo ...`):
/// the prefix is dropped and the id read like git's word. The word is the message up to the
/// first `:`, space or `(`, compared without case (`Branch: renamed`).
pub fn reflog_action(refname: &str, message: &str) -> ReflogAction {
    use ReflogAction as A;
    if refname == super::STASH_REF {
        return A::Stash;
    }
    let (rest, app) = match message.strip_prefix("project: ") {
        Some(rest) => (rest, true),
        None => (message, false),
    };
    let end = rest.find([':', ' ', '(']).unwrap_or(rest.len());
    let word = rest[..end].to_ascii_lowercase();
    let after = rest[end..].trim_start();
    match word.as_str() {
        "commit" if after.starts_with("(amend)") => A::Amend,
        "commit" if after.starts_with("(merge)") => A::Merge,
        "commit" => A::Commit,
        "merge" | "merge.start" | "merge.continue" => A::Merge,
        "pull" | "remote.pull" => A::Pull,
        "initial" if after.starts_with("pull") => A::Pull,
        "rebase" | "rebase.start" | "rebase.continue" | "rebase.abort" => A::Rebase,
        "checkout" | "switch" | "branch.checkout" | "commit.checkout" => A::Checkout,
        "reset" | "branch.reset" => A::Reset,
        "cherry-pick" | "commit.cherry_pick" | "cherry_pick.continue" => A::CherryPick,
        "revert" | "commit.revert" | "revert.continue" => A::Revert,
        "branch" | "branch.create" | "branch.rename" => A::Branch,
        "clone" | "repo.clone" => A::Clone,
        "fetch" | "remote.fetch" => A::Fetch,
        "update" if after.starts_with("by push") => A::Push,
        "push" | "remote.push" => A::Push,
        "undo" if app => A::Undo,
        "redo" if app => A::Redo,
        _ => A::Other,
    }
}

/// Why `name` cannot be the `ref` of `repo.reflog`, `None` if it can: `HEAD`, a full name
/// (`refs/...`) or a short one (`main`, `origin/main`, `v1.0`, `stash`) that is a valid ref
/// name once prefixed. Never a revision (`HEAD~1`, `main@{2}`, an id is looked up as a name)
/// and never something that starts with `-`.
pub fn check_reflog_name(name: &str) -> Option<Message> {
    let valid = name == "HEAD"
        || (!name.starts_with('-')
            && if name.starts_with("refs/") {
                valid_ref_name(name)
            } else {
                valid_ref_name(&format!("refs/{name}"))
            });
    (!valid).then(|| msg!("engine-reflog-name", name = name.escape_debug()))
}

/// The page of a reflog that `repo.reflog` asks the backend for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogQuery {
    /// As given, already checked with [`check_reflog_name`].
    pub name: String,
    /// Entries to skip from the newest.
    pub skip: usize,
    /// Maximum number of entries.
    pub limit: usize,
}

impl ReflogQuery {
    /// The full names `name` may mean, in the order they are tried: the first that exists is
    /// the ref. `HEAD` and a full name only themselves; a short name `refs/heads/<n>`,
    /// `refs/remotes/<n>`, `refs/tags/<n>`, `refs/<n>`. Unlike git (tags first), a branch wins
    /// over a tag with the same name: the UI asks with the branch's name.
    pub fn candidates(&self) -> Vec<String> {
        let name = &self.name;
        if name == "HEAD" || name.starts_with("refs/") {
            return vec![name.clone()];
        }
        ["refs/heads/", "refs/remotes/", "refs/tags/", "refs/"]
            .iter()
            .map(|p| format!("{p}{name}"))
            .collect()
    }
}

/// An entry of the reflog as the backend reads it, before [`reflog_page`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawReflogEntry {
    /// `n` of `<ref>@{n}`: 0 the newest. Not always contiguous: git leaves out an entry whose
    /// value is not a commit (or no longer exists), keeping the numbers of the others.
    pub index: usize,
    /// The value the ref took.
    pub id: Oid,
    /// When (Unix seconds): the entry's time, not the commit's.
    pub date: i64,
    /// The reflog message (`%gs`).
    pub message: String,
    /// The commit's subject (`%s`).
    pub subject: String,
}

/// An entry of `repo.reflog`.
///
/// JSON: `{"selector", "index", "id", "previous", "date", "action", "message", "subject",
/// "on_a_ref"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflogEntry {
    /// `<ref>@{n}` with the full name of the ref (`HEAD@{3}`, `refs/heads/main@{0}`): a rev
    /// git accepts as it is.
    pub selector: String,
    /// `n` of the selector: 0 the newest.
    pub index: usize,
    /// The commit the ref pointed to after this entry.
    pub id: Oid,
    /// The commit before it: the `id` of the next older entry when it is the one just before
    /// (`index + 1`), `null` for the oldest entry (the ref was created, or older entries
    /// expired) and when git left the entry before out (its value is not a commit).
    pub previous: Option<Oid>,
    /// When the ref moved (Unix seconds): the time of the entry, not of the commit.
    pub date: i64,
    /// What moved it, read from `message` ([`reflog_action`]).
    pub action: ReflogAction,
    /// The reflog message as git keeps it (`checkout: moving from main to feature`).
    pub message: String,
    /// The subject of the commit `id`.
    pub subject: String,
    /// `id` is reachable from a local branch, a tag or a remote branch (`git rev-list
    /// --branches --tags --remotes`). HEAD, the stash and the backups in
    /// `refs/project/backup/` do not count: a commit held only by them is what the reflog
    /// is there to find again (`branch.create` at `id`).
    pub on_a_ref: bool,
}

/// A page of the reflog: `repo.reflog`'s result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflogPage {
    /// The full name of the reflog read (`HEAD`, `refs/heads/main`).
    #[serde(rename = "ref")]
    pub name: String,
    /// The entries, newest first.
    pub entries: Vec<ReflogEntry>,
    /// There are older entries after the page (`skip + limit`).
    pub has_more: bool,
}

/// The page of `refname` from `raw`, the entries read from `skip` on, newest first, with
/// **up to `limit + 1`** of them: the one past the page gives the `previous` of the last and
/// `has_more`. `held` tells whether a commit is on a branch, tag or remote branch.
pub fn reflog_page(
    refname: &str,
    mut raw: Vec<RawReflogEntry>,
    limit: usize,
    held: impl Fn(&Oid) -> bool,
) -> ReflogPage {
    let has_more = raw.len() > limit;
    let previous: Vec<Option<Oid>> = (0..raw.len())
        .map(|i| {
            raw.get(i + 1)
                .filter(|next| next.index == raw[i].index + 1)
                .map(|next| next.id)
        })
        .collect();
    raw.truncate(limit);
    let entries = raw
        .into_iter()
        .zip(previous)
        .map(|(e, previous)| ReflogEntry {
            selector: format!("{refname}@{{{}}}", e.index),
            index: e.index,
            action: reflog_action(refname, &e.message),
            on_a_ref: held(&e.id),
            id: e.id,
            previous,
            date: e.date,
            message: e.message,
            subject: e.subject,
        })
        .collect();
    ReflogPage {
        name: refname.to_owned(),
        entries,
        has_more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_of_git_and_of_the_app() {
        use ReflogAction as A;
        let cases = [
            ("commit: add x", A::Commit),
            ("commit (initial): first", A::Commit),
            ("commit (amend): fixed", A::Amend),
            ("commit (merge): Merge branch 'x'", A::Merge),
            ("merge feature: Fast-forward", A::Merge),
            ("project: merge.start: Fast-forward", A::Merge),
            ("checkout: moving from main to feature", A::Checkout),
            ("reset: moving to HEAD~1", A::Reset),
            ("project: reset (hard) to 0123 (HEAD~1)", A::Reset),
            ("rebase (start): checkout main", A::Rebase),
            ("rebase -i (finish): returning to refs/heads/x", A::Rebase),
            ("rebase: fast-forward", A::Rebase),
            ("project: rebase.start (pick): x", A::Rebase),
            ("project: rebase.start: reworded", A::Rebase),
            ("pull: Fast-forward", A::Pull),
            ("pull --rebase (start): checkout 0123", A::Pull),
            ("initial pull", A::Pull),
            ("project: remote.pull: Fast-forward", A::Pull),
            ("cherry-pick: x", A::CherryPick),
            ("project: commit.cherry_pick: x", A::CherryPick),
            ("revert: Revert \"x\"", A::Revert),
            ("project: commit.revert: Revert \"x\"", A::Revert),
            ("branch: Created from HEAD", A::Branch),
            ("Branch: renamed refs/heads/a to refs/heads/b", A::Branch),
            ("project: branch.create feat at 0123", A::Branch),
            ("clone: from https://example.com/x.git", A::Clone),
            ("fetch origin: fast-forward", A::Fetch),
            ("fetch: storing head", A::Fetch),
            ("update by push", A::Push),
            ("project: undo Commit 0123 «x»", A::Undo),
            ("project: redo Commit 0123 «x»", A::Redo),
            ("undo something", A::Other),
            ("committed by a script", A::Other),
            ("", A::Other),
            ("project: backup of x", A::Other),
        ];
        for (message, action) in cases {
            assert_eq!(reflog_action("HEAD", message), action, "{message}");
        }
        assert_eq!(reflog_action("refs/stash", "On main: x"), A::Stash);
        assert_eq!(
            serde_json::to_value(A::CherryPick).unwrap(),
            serde_json::json!("cherry-pick")
        );
    }

    #[test]
    fn names_accepted_and_refused() {
        for ok in [
            "HEAD",
            "main",
            "origin/main",
            "refs/heads/main",
            "stash",
            "v1.0",
        ] {
            assert!(check_reflog_name(ok).is_none(), "{ok}");
        }
        for bad in [
            "",
            "-p",
            "--all",
            "HEAD~1",
            "main@{2}",
            "a..b",
            "x^",
            "refs/",
            "a b",
            "a:b",
            "@{1}",
            "refs/heads/x.lock",
            "-",
        ] {
            assert!(check_reflog_name(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn candidates_prefer_the_branch() {
        let q = |name: &str| ReflogQuery {
            name: name.to_owned(),
            skip: 0,
            limit: 1,
        };
        assert_eq!(q("HEAD").candidates(), ["HEAD"]);
        assert_eq!(q("refs/heads/x").candidates(), ["refs/heads/x"]);
        assert_eq!(
            q("x").candidates(),
            ["refs/heads/x", "refs/remotes/x", "refs/tags/x", "refs/x"]
        );
    }

    #[test]
    fn previous_and_more_from_the_entry_past_the_page() {
        let id = |n: u8| Oid::from_bytes([n; 20]);
        let raw = |index: usize, n: u8| RawReflogEntry {
            index,
            id: id(n),
            date: 100 - index as i64,
            message: "commit: x".to_owned(),
            subject: "x".to_owned(),
        };
        // Entry 3 was left out by git: 2 has no known previous.
        let page = reflog_page(
            "HEAD",
            vec![raw(0, 1), raw(1, 2), raw(2, 3), raw(4, 4)],
            3,
            |o| *o == id(1),
        );
        assert!(page.has_more);
        let previous: Vec<_> = page.entries.iter().map(|e| e.previous).collect();
        assert_eq!(previous, [Some(id(2)), Some(id(3)), None]);
        assert_eq!(page.entries[2].selector, "HEAD@{2}");
        assert!(page.entries[0].on_a_ref);
        assert!(!page.entries[1].on_a_ref);
        let last = reflog_page("refs/heads/m", vec![raw(5, 1)], 3, |_| true);
        assert!(!last.has_more);
        assert_eq!(last.entries[0].previous, None);
        assert_eq!(last.entries[0].selector, "refs/heads/m@{5}");
    }
}
