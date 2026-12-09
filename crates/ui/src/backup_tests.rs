use super::*;
use crate::test_util::oid;
use project_engine::BackupKind;

fn info(n: u64, kind: BackupKind, created: i64, in_journal: bool) -> BackupInfo {
    BackupInfo {
        name: format!("refs/project/backup/{}-{n}", kind.as_str()),
        id: oid(n),
        kind,
        created,
        subject: format!("s{n}"),
        held_elsewhere: false,
        in_journal,
        in_operation: false,
        stash_like: kind == BackupKind::Discard,
    }
}

fn listed(list: Vec<BackupInfo>) -> BackupBox {
    let mut b = BackupBox::default();
    b.open();
    b.list_sent();
    b.receive_list(Ok(json!({ "backups": list })));
    b
}

const DAY: i64 = 86_400;
const NOW: i64 = 1_800_000_000;

fn sample() -> BackupBox {
    listed(vec![
        info(1, BackupKind::Discard, NOW - DAY, true),
        info(2, BackupKind::Amend, NOW - 40 * DAY, false),
        info(3, BackupKind::Index, NOW - 50 * DAY, true),
        info(4, BackupKind::Undo, 0, false),
    ])
}

#[test]
fn a_click_selects_one_and_ctrl_click_adds_or_removes() {
    let mut b = sample();
    assert!(b.shown().is_none());
    b.select(b.list().unwrap()[1].name.clone(), false);
    assert_eq!(b.shown().map(|i| i.id), Some(oid(2)));
    b.select(b.list().unwrap()[3].name.clone(), true);
    assert_eq!(b.selection().len(), 2);
    // The last one clicked is shown.
    assert_eq!(b.shown().map(|i| i.id), Some(oid(4)));
    b.select(b.list().unwrap()[3].name.clone(), true);
    assert_eq!(b.shown().map(|i| i.id), Some(oid(2)));
    b.select(b.list().unwrap()[0].name.clone(), false);
    assert_eq!(b.selection().len(), 1);
}

#[test]
fn the_old_ones_are_counted_with_those_the_journal_keeps() {
    let b = sample();
    // 2 and 4 (no date: 0) go, 3 is kept for the journal, 1 is recent.
    assert_eq!(b.old(NOW), (2, 1));
}

#[test]
fn delete_asks_the_engine_then_confirms_with_the_ids_seen() {
    let mut b = sample();
    b.select(b.list().unwrap()[1].name.clone(), false);
    b.select(b.list().unwrap()[3].name.clone(), true);
    let params = b.start_delete().expect("checks first");
    assert_eq!(params["confirm"], false);
    assert_eq!(params["refs"][0]["id"], oid(2).to_string());
    assert_eq!(params["refs"].as_array().unwrap().len(), 2);
    // Nothing to draw while the engine checks, but the view is busy.
    assert!(b.dialog().is_none() && b.modal_open());
    let asked = b.receive_delete(
        Err("confirmation required".into()),
        Some(ErrorKind::ConfirmRequired),
        Some("deletes 2 backups for good".into()),
        None,
    );
    assert!(matches!(asked, Deleted::Shown));
    assert!(matches!(
        b.dialog(),
        Some(Dialog::Delete { phase: Phase::Confirm(r), .. }) if r.contains("for good")
    ));
    let params = b.confirm_delete().expect("confirmed");
    assert_eq!(params["confirm"], true);
    let left = vec![info(1, BackupKind::Discard, NOW - DAY, true)];
    let result = json!({
        "deleted": [{ "ref": "refs/project/backup/amend-2", "id": oid(2).to_string() }],
        "kept": [],
        "note": { "text": "1 backup deleted", "key": "x", "args": {} },
        "backups": left,
    });
    assert!(matches!(
        b.receive_delete(Ok(result), None, None, None),
        Deleted::Done(_)
    ));
    assert_eq!(b.list().unwrap().len(), 1);
    assert!(b.selection().is_empty() && !b.modal_open());
}

#[test]
fn a_backup_named_by_the_journal_cannot_be_deleted_by_name() {
    let mut b = sample();
    b.select(b.list().unwrap()[0].name.clone(), false);
    assert!(b.delete_blocked().is_some());
    assert!(b.start_delete().is_none());
}

#[test]
fn a_refusal_stays_in_the_dialog_until_closed() {
    let mut b = sample();
    b.select(b.list().unwrap()[1].name.clone(), false);
    b.start_delete();
    let refused = b.receive_delete(
        Err("changed since it was listed".into()),
        Some(ErrorKind::NotAllowed),
        None,
        None,
    );
    assert!(matches!(refused, Deleted::Refused));
    assert!(matches!(
        b.dialog(),
        Some(Dialog::Delete { phase: Phase::Refused(m), .. }) if m.contains("since it was listed")
    ));
    b.close_dialog();
    assert!(!b.modal_open());
}

#[test]
fn only_a_stash_like_backup_opens_the_apply_dialog() {
    let mut b = sample();
    b.select(b.list().unwrap()[1].name.clone(), false);
    assert!(!b.open_apply());
    b.select(b.list().unwrap()[0].name.clone(), false);
    assert!(b.open_apply());
    assert_eq!(b.take_apply().map(|i| i.id), Some(oid(1)));
    assert!(!b.modal_open());
}

#[test]
fn delete_old_sends_the_days() {
    let mut b = sample();
    let params = b.start_delete_old().unwrap();
    assert_eq!(params["older_than_days"], 30);
    assert_eq!(params["confirm"], false);
    assert!(params.get("refs").is_none());
}

#[test]
fn delete_old_confirms_only_the_backups_the_engine_listed() {
    let mut b = sample();
    b.start_delete_old().unwrap();
    let listed = json!([{ "ref": "refs/project/backup/amend-2", "id": oid(2).to_string() }]);
    let asked = b.receive_delete(
        Err("confirmation required".into()),
        Some(ErrorKind::ConfirmRequired),
        Some("deletes 1 backup for good".into()),
        Some(listed.to_string()),
    );
    assert!(matches!(asked, Deleted::Shown));
    let params = b.confirm_delete().expect("confirmed");
    assert_eq!(params["confirm"], true);
    assert_eq!(params["older_than_days"], 30);
    assert_eq!(params["expected"], listed);
    // The engine refuses a set changed since: the dialog says why.
    let refused = b.receive_delete(
        Err("no longer the ones listed".into()),
        Some(ErrorKind::NotAllowed),
        None,
        None,
    );
    assert!(matches!(refused, Deleted::Refused));
}

#[test]
fn delete_old_without_the_list_is_not_confirmed() {
    let mut b = sample();
    b.start_delete_old().unwrap();
    let asked = b.receive_delete(
        Err("confirmation required".into()),
        Some(ErrorKind::ConfirmRequired),
        Some("deletes 1 backup for good".into()),
        None,
    );
    assert!(matches!(asked, Deleted::Refused));
    assert!(matches!(
        b.dialog(),
        Some(Dialog::Delete {
            phase: Phase::Refused(_),
            ..
        })
    ));
    assert!(b.confirm_delete().is_none());
}

#[test]
fn a_backup_of_the_operation_in_progress_is_kept_and_cannot_be_deleted() {
    let mut running = info(5, BackupKind::Rebase, NOW - 60 * DAY, false);
    running.in_operation = true;
    let mut b = listed(vec![
        running,
        info(2, BackupKind::Amend, NOW - 40 * DAY, false),
    ]);
    assert_eq!(b.old(NOW), (1, 1));
    b.select(b.list().unwrap()[0].name.clone(), false);
    assert_eq!(b.shown().unwrap().kind, BackupKind::Rebase);
    assert!(b.delete_blocked().is_some());
    assert!(b.start_delete().is_none());
    assert!(tooltip(b.shown().unwrap()).contains(&tr!("backup-in-operation-hint")));
}
