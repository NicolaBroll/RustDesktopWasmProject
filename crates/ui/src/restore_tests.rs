use super::*;
use crate::test_util::oid;

fn path(p: &str) -> RepoPath {
    RepoPath::from(p)
}

#[test]
fn this_version_is_off_for_a_deleted_file_and_a_submodule() {
    let a = path("a.txt");
    let ok = this_version(oid(1), &a, Change::Modified, false).unwrap();
    assert_eq!(ok.rev, oid(1));
    assert!(!ok.before);
    assert!(
        this_version(oid(1), &a, Change::Deleted, false)
            .unwrap_err()
            .contains("deleted")
    );
    assert!(
        this_version(oid(1), &a, Change::Modified, true)
            .unwrap_err()
            .contains("submodule")
    );
}

#[test]
fn the_version_before_is_off_for_an_added_or_copied_file_and_at_the_old_path_of_a_rename() {
    let new = path("new.txt");
    let old = path("old.txt");
    assert!(
        before_version(oid(1), Some(oid(2)), &new, None, Change::Added, false)
            .unwrap_err()
            .contains("added")
    );
    assert!(
        before_version(
            oid(1),
            Some(oid(2)),
            &new,
            Some(&old),
            Change::Copied,
            false
        )
        .unwrap_err()
        .contains("copy")
    );
    let renamed = before_version(
        oid(1),
        Some(oid(2)),
        &new,
        Some(&old),
        Change::Renamed,
        false,
    )
    .unwrap();
    assert_eq!(renamed.path, old);
    assert_eq!(renamed.rev, oid(2));
    assert!(
        before_version(oid(1), None, &old, None, Change::Modified, false)
            .unwrap_err()
            .contains("first commit")
    );
    // A deleted file comes back from before the commit.
    let deleted = before_version(oid(1), Some(oid(2)), &new, None, Change::Deleted, false).unwrap();
    assert_eq!(deleted.path, new);
}

#[test]
fn a_restore_asks_then_confirms_and_a_refusal_stays_in_the_dialog() {
    let target = this_version(oid(1), &path("a.txt"), Change::Modified, false).unwrap();
    let mut restore = RestoreBox::default();
    let params = restore.start(target.clone()).unwrap();
    assert_eq!(
        params,
        serde_json::json!({ "path": "a.txt", "rev": oid(1).to_string() })
    );
    assert!(restore.start(target.clone()).is_none(), "one at a time");
    assert!(!restore.modal_open());
    let received = restore.receive(
        Err("confirmation required".into()),
        Some(ErrorKind::ConfirmRequired),
        Some("its local changes will first be saved".into()),
    );
    assert!(matches!(received, Received::Confirm));
    assert_eq!(
        restore.dialog().unwrap().phase,
        Phase::Confirm {
            reason: "its local changes will first be saved".into()
        }
    );
    let params = restore.confirmed().unwrap();
    assert_eq!(params["confirm"], true);
    assert!(!restore.modal_open());
    // The write is refused: the dialog shows why.
    let received = restore.receive(
        Err("a.txt has a conflict".into()),
        Some(ErrorKind::NotAllowed),
        None,
    );
    assert!(matches!(received, Received::Failed { reload: false }));
    assert_eq!(
        restore.dialog().unwrap().phase,
        Phase::Refused {
            message: "a.txt has a conflict".into()
        }
    );
    restore.cancel();
    assert!(restore.dialog().is_none());
    assert!(restore.start(target).is_some());
}

#[test]
fn cancel_closes_the_confirmation_without_writing() {
    let target = this_version(oid(1), &path("a.txt"), Change::Modified, false).unwrap();
    let mut restore = RestoreBox::default();
    restore.start(target);
    restore.receive(Err(String::new()), Some(ErrorKind::ConfirmRequired), None);
    restore.cancel();
    assert!(restore.confirmed().is_none());
    assert!(restore.dialog().is_none());
}
