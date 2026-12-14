//! The reflogs of the [`MemoryBackend`] (`repo.reflog`, S71): like git with
//! `core.logAllRefUpdates=true`, HEAD, the local branches and the remote branches have one;
//! tags do not. `refs/stash` is read from the stash list.
//!
//! Every write that can move refs goes through [`MemoryBackend::logged`]: the refs before and
//! after are compared and each one that moved (or was created) gets an entry with the
//! message git (or the app's `GIT_REFLOG_ACTION`) would write; a deleted ref loses its reflog,
//! as in git. HEAD gets an entry when its commit or its branch changed (a checkout between
//! two branches on the same commit too). A renamed branch or remote keeps its reflog
//! ([`MemoryBackend::logged_rename`]). The building methods (`set_branch`, `detach_head`...)
//! write no entry: [`MemoryBackend::move_branch_outside`] stands for a command run from the
//! terminal.

use super::{HEADS, HeadRef, MemoryBackend, REMOTES};
use crate::EngineError;
use crate::git::{RawReflogEntry, ReflogPage, ReflogQuery, STASH_REF, reflog_page};
use project_domain::Oid;
use std::collections::BTreeMap;

/// An entry of a reflog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MemoryReflogEntry {
    /// The value the ref took (the old one is not kept: like the `CliBackend`, `previous`
    /// comes from the next older entry).
    pub(super) new: Oid,
    pub(super) time: i64,
    pub(super) message: String,
}

/// HEAD and the refs that have a reflog, before a write.
#[derive(Debug, Clone)]
pub(super) struct RefState {
    pub(super) head: HeadRef,
    pub(super) head_target: Option<Oid>,
    refs: BTreeMap<String, Oid>,
}

/// The refs with a reflog: local and remote branches (`HEAD` apart).
fn logged_ref(name: &str) -> bool {
    name.starts_with(HEADS) || name.starts_with(REMOTES)
}

impl RefState {
    /// HEAD as `checkout: moving from <x>` names it: the branch, or the full id.
    pub(super) fn head_label(&self) -> String {
        head_label(&self.head)
    }
}

fn head_label(head: &HeadRef) -> String {
    match head {
        HeadRef::Branch(name) => name.clone(),
        HeadRef::Detached(id) => id.to_string(),
    }
}

impl MemoryBackend {
    /// HEAD and the refs that have a reflog now.
    pub(super) fn ref_state(&self) -> RefState {
        RefState {
            head: self.head.clone(),
            head_target: self.head_target(),
            refs: self
                .refs
                .iter()
                .filter(|(name, _)| logged_ref(name))
                .map(|(name, entry)| (name.clone(), entry.target))
                .collect(),
        }
    }

    /// Runs `write`, then adds an entry with `message` (computed afterwards, from the new
    /// state and the one before) to the reflog of every ref it moved, also when it failed
    /// halfway.
    pub(super) fn logged<T>(
        &mut self,
        message: impl FnOnce(&Self, &RefState) -> String,
        write: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let before = self.ref_state();
        let out = write(self);
        let message = message(self, &before);
        let time = self.reflog_time();
        self.log_moves(&before, time, &message);
        out
    }

    /// [`MemoryBackend::logged`] for a rename of the refs under `from` to `to` (a full
    /// branch name, or a remote's `refs/remotes/<name>/`): the reflogs follow the refs, as with
    /// `git branch -m` and `git remote rename`, and the renamed branch gets `message`.
    pub(super) fn logged_rename<T>(
        &mut self,
        from: &str,
        to: &str,
        message: &str,
        write: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let mut before = self.ref_state();
        let out = write(self);
        let time = self.reflog_time();
        let renamed = |name: &str| name.strip_prefix(from).map(|rest| format!("{to}{rest}"));
        let moved: Vec<(String, String)> = before
            .refs
            .keys()
            .filter_map(|name| Some((name.clone(), renamed(name)?)))
            .filter(|(old, new)| !self.refs.contains_key(old) && self.refs.contains_key(new))
            .collect();
        for (old, new) in &moved {
            if let Some(log) = self.reflogs.remove(old) {
                self.reflogs.insert(new.clone(), log);
            }
            if let Some(target) = before.refs.remove(old) {
                before.refs.insert(new.clone(), target);
                if !to.ends_with('/') {
                    // A branch: the entry of the rename, on the same commit.
                    self.push_entry(new, target, time, message.to_owned());
                }
            }
        }
        if let (HeadRef::Branch(old), HeadRef::Branch(new)) = (&before.head, &self.head)
            && moved
                .iter()
                .any(|(a, b)| *a == format!("{HEADS}{old}") && *b == format!("{HEADS}{new}"))
        {
            before.head = self.head.clone();
            if let Some(target) = before.head_target {
                self.push_entry("HEAD", target, time, message.to_owned());
            }
        }
        self.log_moves(&before, time, message);
        out
    }

    /// The entries for what changed since `before`.
    fn log_moves(&mut self, before: &RefState, time: i64, message: &str) {
        let after = self.ref_state();
        for (name, old) in &before.refs {
            if !after.refs.contains_key(name) {
                self.reflogs.remove(name);
            } else if after.refs[name] != *old {
                self.push_entry(name, after.refs[name], time, message.to_owned());
            }
        }
        for (name, new) in &after.refs {
            if !before.refs.contains_key(name) {
                self.reflogs.remove(name);
                self.push_entry(name, *new, time, message.to_owned());
            }
        }
        let head_moved = after.head_target != before.head_target || after.head != before.head;
        if let (true, Some(new)) = (head_moved, after.head_target) {
            self.push_entry("HEAD", new, time, message.to_owned());
        }
    }

    /// An entry at `time`: one time for all the entries of a write, as git does.
    fn push_entry(&mut self, name: &str, new: Oid, time: i64, message: String) {
        self.reflogs
            .entry(name.to_owned())
            .or_default()
            .push(MemoryReflogEntry { new, time, message });
    }

    /// The time of a new entry: that of the newest commit (the one just written), and never
    /// before the last entry.
    fn reflog_time(&self) -> i64 {
        let newest_commit = self.commits.values().map(|c| c.committer.time).max();
        let last_entry = self
            .reflogs
            .values()
            .flat_map(|log| log.iter().map(|e| e.time + 1))
            .max();
        newest_commit
            .into_iter()
            .chain(last_entry)
            .max()
            .unwrap_or(super::commit::START)
    }

    /// Moves the local branch `name` to `target` with a reflog entry `message`, like a command
    /// run from the terminal (`git reset --hard <target>`: `reset: moving to <target>`); HEAD's
    /// reflog too if HEAD is on the branch. For tests.
    pub fn move_branch_outside(&mut self, name: &str, target: Oid, message: &str) {
        self.logged(
            |_, _| message.to_owned(),
            |repo| repo.set_branch(name, target),
        );
    }

    /// The reflog message of a checkout from `before` to the current HEAD.
    pub(super) fn checkout_message(&self, before: &RefState) -> String {
        format!(
            "checkout: moving from {} to {}",
            before.head_label(),
            head_label(&self.head)
        )
    }

    /// `refs/heads/<branch>` of HEAD, or the full id when detached.
    pub(super) fn head_ref_name(&self) -> String {
        match &self.head {
            HeadRef::Branch(name) => format!("{HEADS}{name}"),
            HeadRef::Detached(id) => id.to_string(),
        }
    }

    /// The message of a rebase step of command `id` (`rebase.start`, `rebase.continue`), as
    /// git writes it with `GIT_REFLOG_ACTION=project: <id>`: `(finish)` once the branch is back,
    /// `(stopped)` when it stopped (HEAD detached on the commits rewritten so far).
    pub(super) fn rebase_message(&self, id: &str) -> String {
        if self.rebase_state.is_some() {
            format!("project: {id} (stopped)")
        } else {
            format!(
                "project: {id} (finish): returning to {}",
                self.head_ref_name()
            )
        }
    }

    /// The subject of the commit HEAD is on, empty if none.
    pub(super) fn head_subject(&self) -> String {
        self.head_target()
            .and_then(|id| self.commits.get(&id))
            .map(|c| c.summary.clone())
            .unwrap_or_default()
    }

    /// [`GitRead::reflog`](crate::GitRead::reflog).
    pub(super) fn read_reflog(&self, query: &ReflogQuery) -> Result<ReflogPage, EngineError> {
        let name = query
            .candidates()
            .into_iter()
            .find(|c| c == "HEAD" || self.refs.contains_key(c))
            .ok_or_else(|| EngineError::UnknownRev(query.name.clone()))?;
        // Oldest first, as in the file.
        let log: Vec<MemoryReflogEntry> = if name == STASH_REF {
            self.stashes
                .iter()
                .rev()
                .map(|s| MemoryReflogEntry {
                    new: s.id,
                    time: s.time,
                    message: s.message.clone(),
                })
                .collect()
        } else {
            self.reflogs.get(&name).cloned().unwrap_or_default()
        };
        let raw = log
            .iter()
            .rev()
            .enumerate()
            .skip(query.skip)
            .take(query.limit.saturating_add(1))
            .map(|(index, e)| RawReflogEntry {
                index,
                id: e.new,
                date: e.time,
                message: e.message.clone(),
                subject: self
                    .commits
                    .get(&e.new)
                    .map(|c| c.summary.clone())
                    .unwrap_or_default(),
            })
            .collect();
        let held = self.held_by_refs();
        Ok(reflog_page(&name, raw, query.limit, |id| held.contains(id)))
    }

    /// The commits reachable from a local branch, a tag or a remote branch.
    fn held_by_refs(&self) -> std::collections::BTreeSet<Oid> {
        self.reachable_from(
            self.refs
                .iter()
                .filter(|(name, _)| {
                    [HEADS, REMOTES, super::TAGS]
                        .iter()
                        .any(|p| name.starts_with(p))
                })
                .map(|(_, entry)| entry.target),
        )
    }
}
