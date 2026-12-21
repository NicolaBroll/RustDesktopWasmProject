//! Helpers shared by the engine's unit tests.

use project_domain::Oid;
use serde_json::Value;

use crate::MemoryBackend;

/// The fake id of seed `n` ([`MemoryBackend::fake_oid`]).
pub(crate) fn oid(n: u64) -> Oid {
    MemoryBackend::fake_oid(n)
}

/// Reads `out` as `T` and checks that `T` gives the same JSON again: the UI deserializes the
/// command results into these types.
pub(crate) fn same<T: serde::de::DeserializeOwned + serde::Serialize>(out: Value) -> T {
    let typed: T = serde_json::from_value(out.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), out);
    typed
}

/// A repo with one commit and one tracked file `path` in three versions: `head` committed,
/// `index` staged, `worktree` on disk (equal versions = no change on that side).
pub(crate) fn three_versions(path: &str, head: &str, index: &str, worktree: &str) -> MemoryBackend {
    use crate::{CommitRequest, GitIndex, GitRead};
    use project_domain::{Change, EntryKind, RepoPath, StatusEntry, TrackedInfo};

    let file = RepoPath::from(path);
    let mut repo = MemoryBackend::new();
    repo.set_identity("Eva", "eva@example.com");
    repo.set_worktree_file(path, head);
    repo.set_entries(vec![StatusEntry {
        path: file.clone(),
        index: Change::Untracked,
        worktree: Change::Untracked,
        kind: EntryKind::Untracked,
    }]);
    repo.stage(std::slice::from_ref(&file)).unwrap();
    repo.commit(&CommitRequest::new("base")).unwrap();
    let committed = repo.show_commit("HEAD").unwrap().files[0].new_oid;
    let modified = |repo: &mut MemoryBackend, index_oid| {
        repo.set_entries(vec![StatusEntry {
            path: file.clone(),
            index: if index_oid == committed {
                Change::Unmodified
            } else {
                Change::Modified
            },
            worktree: Change::Modified,
            kind: EntryKind::Ordinary(TrackedInfo {
                submodule: None,
                mode_head: 0o100644,
                mode_index: 0o100644,
                mode_worktree: 0o100644,
                oid_head: committed,
                oid_index: index_oid,
            }),
        }]);
    };
    let mut index_oid = committed;
    if index != head {
        repo.set_worktree_file(path, index);
        modified(&mut repo, committed);
        repo.stage(std::slice::from_ref(&file)).unwrap();
        let status = repo.status().unwrap();
        let EntryKind::Ordinary(info) = &status.entries[0].kind else {
            panic!("a tracked file");
        };
        index_oid = info.oid_index;
    }
    if worktree != index {
        repo.set_worktree_file(path, worktree);
        modified(&mut repo, index_oid);
    }
    repo
}
