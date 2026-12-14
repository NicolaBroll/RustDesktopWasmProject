use super::*;
use crate::test_util::oid;
use serde_json::json;

fn entry(index: usize, n: u64, action: &str, on_a_ref: bool) -> Value {
    json!({
        "selector": format!("HEAD@{{{index}}}"),
        "index": index,
        "id": oid(n).to_string(),
        "previous": null,
        "date": 1_700_000_000 - i64::try_from(index).unwrap() * 60,
        "action": action,
        "message": format!("{action}: entry {n}"),
        "subject": format!("s{n}"),
        "on_a_ref": on_a_ref,
    })
}

fn page(entries: Vec<Value>, has_more: bool) -> Value {
    json!({ "ref": "HEAD", "entries": entries, "has_more": has_more })
}

#[test]
fn a_refresh_keeps_the_length_and_the_selection_follows_its_entry() {
    let mut b = ReflogBox::default();
    b.open(None);
    let (params, seq) = b.start_refresh();
    assert_eq!(params, json!({ "skip": 0, "limit": PAGE }));
    b.receive(
        seq,
        Ok(page(
            vec![entry(0, 2, "commit", true), entry(1, 1, "commit", true)],
            true,
        )),
    );
    b.select(1);
    assert_eq!(b.shown().unwrap().id, oid(1));

    // The next page, appended.
    let (params, more) = b.start_more().unwrap();
    assert_eq!(params, json!({ "skip": 2, "limit": PAGE }));
    assert!(b.loading_more());
    assert!(b.start_more().is_none(), "one at a time");
    b.receive(more, Ok(page(vec![entry(2, 9, "reset", false)], false)));
    assert_eq!(b.entries().unwrap().len(), 3);
    assert!(!b.has_more());
    assert!(b.start_more().is_none());

    // A write added an entry at the top: the selection follows entry 1 to its new place.
    let (params, seq) = b.start_refresh();
    assert_eq!(params, json!({ "skip": 0, "limit": PAGE }));
    let mut moved = entry(2, 1, "commit", true);
    moved["message"] = json!("commit: entry 1");
    moved["date"] = json!(1_700_000_000 - 60);
    b.receive(
        seq,
        Ok(page(
            vec![
                entry(0, 3, "checkout", true),
                entry(1, 2, "commit", true),
                moved,
            ],
            true,
        )),
    );
    let shown = b.shown().unwrap();
    assert_eq!((shown.id, shown.index), (oid(1), 2));
}

#[test]
fn an_older_answer_is_dropped_and_another_ref_starts_again() {
    let mut b = ReflogBox::default();
    b.open(None);
    let (_, old) = b.start_refresh();
    let (_, new) = b.start_refresh();
    b.receive(old, Ok(page(vec![entry(0, 5, "commit", true)], false)));
    assert!(b.entries().is_none(), "the older answer is dropped");
    b.receive(new, Ok(page(vec![entry(0, 6, "commit", true)], false)));
    assert_eq!(b.entries().unwrap()[0].id, oid(6));
    b.select(0);

    // Another reflog: nothing of HEAD's stays; the same one again keeps it.
    b.open(Some("refs/heads/main".to_owned()));
    assert!(b.entries().is_none() && b.shown().is_none());
    assert_eq!(b.title_name(), "main");
    let (params, seq) = b.start_refresh();
    assert_eq!(params["ref"], "refs/heads/main");
    b.receive(seq, Err("boom".to_owned()));
    assert_eq!(b.error(), Some("boom"));
    b.close();
    b.open(Some("refs/heads/main".to_owned()));
    assert_eq!(b.error(), Some("boom"));
}

#[test]
fn reset_is_offered_only_for_the_current_branch() {
    let head = Head::Branch {
        name: "main".to_owned(),
        target: Some(oid(1)),
    };
    let (label, blocked) = reset_gate(None, &head, false);
    assert_eq!(label, "Reset “main” to here…");
    assert!(blocked.is_none());
    assert!(
        reset_gate(Some("refs/heads/main"), &head, false)
            .1
            .is_none()
    );
    let (label, blocked) = reset_gate(Some("refs/heads/feature"), &head, false);
    assert_eq!(label, "Reset “feature” to here…");
    assert!(blocked.unwrap().contains("check it out first"));
    assert!(
        reset_gate(None, &head, true).1.is_some(),
        "operation in progress"
    );
    let detached = Head::Detached(oid(1));
    assert_eq!(reset_gate(None, &detached, false).0, "Reset HEAD to here…");
}

#[test]
fn every_action_has_a_label_and_a_group() {
    use ReflogAction as R;
    let all = [
        R::Commit,
        R::Amend,
        R::Merge,
        R::Checkout,
        R::Reset,
        R::Rebase,
        R::Pull,
        R::CherryPick,
        R::Revert,
        R::Branch,
        R::Clone,
        R::Fetch,
        R::Push,
        R::Stash,
        R::Undo,
        R::Redo,
        R::Other,
    ];
    for action in all {
        // The kebab-case name is the engine's JSON one.
        assert_eq!(json!(action), json!(action_name(action)));
        assert!(!action_label(action).is_empty());
    }
    assert_eq!(action_label(R::CherryPick), "Cherry-pick");
    assert_eq!(group(R::Reset), Group::Moved);
}
