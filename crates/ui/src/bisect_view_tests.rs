//! The bisect (S70) drawn: the commit menu's entries and the start dialog, the operation
//! panel with its counts and buttons, the marks in the graph, the end, a bisect started from
//! the terminal and the refusal of a step for local changes.

use super::*;
use crate::bisect::tests::{dirty, linear};
use crate::bisect::{Action as B, Side};
use project_engine::BisectMark;

fn bisect(action: B) -> crate::Action {
    A::Bisect(action)
}

/// Clicks with `button` on the last text equal to `text`: the row of the list rather than the
/// details panel, the dialog's button rather than the toolbar's.
#[track_caller]
fn click_last(
    screen: &mut Screen,
    painted: &[Painted],
    text: &str,
    button: egui::PointerButton,
) -> Vec<Painted> {
    let Some(target) = painted.iter().rev().find(|p| p.text == text) else {
        panic!("{text:?} is not on screen");
    };
    screen.click(target.pos + egui::vec2(4.0, 6.0), button)
}

#[test]
fn a_bisect_from_the_commit_menu_to_the_first_bad_commit() {
    let mut screen = Screen::open(linear(8));
    let painted = screen.frames(1);
    // The commit menu: the two starts.
    let menu = click_last(&mut screen, &painted, "c8", Secondary);
    assert_shows(
        &menu,
        &["Bisect: start here as bad…", "Bisect: start here as good…"],
    );
    let dialog = screen.click_on(&menu, "Bisect: start here as bad…", Primary);
    assert_shows(
        &dialog,
        &[
            "Start a bisect",
            "has the problem (bad)",
            "A commit without the problem (good):",
            "Refs…",
            "Start bisect",
            "Cancel",
        ],
    );
    screen.act(bisect(B::Other(oid(1).to_string())));
    let painted = screen.frames(1);
    let painted = screen.click_on(&painted, "Start bisect", Primary);
    // The panel: counts, the commit to test, the buttons; the graph's marks.
    assert_shows(
        &painted,
        &[
            "Bisect in progress",
            "3 revisions left to test after this (about 2 steps).",
            "Commit to test:",
            "c4",
            "Good",
            "Bad",
            "Skip",
            "End bisect",
            "to test",
            "good",
            "bad",
            "Good commits: 1 · skipped: 0",
        ],
    );
    assert_eq!(screen.repo().shown_commit(), Some(oid(4)));
    // Undo waits for the end.
    assert!(!view::undo_enabled(
        screen.repo(),
        crate::discard::UndoOp::Undo,
        false
    ));

    // Good at 4, bad at 6, good at 5... with the buttons of the panel.
    let mut painted = screen.click_on(&painted, "Good", Primary);
    for _ in 0..4 {
        let state = screen.repo().bisect.state().expect("bisect").clone();
        if state.first_bad.is_some() {
            break;
        }
        let bad = state.current >= oid(6);
        painted = screen.click_on(&painted, if bad { "Bad" } else { "Good" }, Primary);
    }
    let state = screen.repo().bisect.state().expect("bisect").clone();
    assert_eq!(state.first_bad, Some(oid(6)));
    assert_eq!(screen.repo().shown_commit(), Some(oid(6)));
    assert_shows(
        &painted,
        &["is the first bad commit.", "first bad", "End bisect"],
    );
    assert!(
        !painted.iter().any(|p| p.text == "Skip"),
        "no more marks at the end"
    );

    let painted = screen.click_on(&painted, "End bisect", Primary);
    assert!(screen.repo().bisect.state().is_none());
    assert!(!painted.iter().any(|p| p.text == "Bisect in progress"));
    assert_shows(&painted, &["Bisect ended: back on main"]);
}

#[test]
fn the_menu_marks_any_commit_during_a_bisect_and_skip_can_end_it() {
    let mut screen = Screen::open(linear(3));
    screen.act(bisect(B::Open {
        side: Side::Good,
        id: oid(1),
        what: "c1".to_owned(),
    }));
    let painted = screen.frames(1);
    assert_shows(&painted, &["does not have the problem (good)", "HEAD"]);
    let painted = screen.act(bisect(B::Submit));
    assert_shows(&painted, &["Bisect in progress", "c2"]);
    let menu = click_last(&mut screen, &painted, "c3", Secondary);
    assert_shows(
        &menu,
        &[
            "Bisect: mark as good",
            "Bisect: mark as bad",
            "Bisect: mark as skipped",
        ],
    );
    assert!(!menu.iter().any(|p| p.text == "Bisect: start here as bad…"));
    screen.click(ELSEWHERE, Primary);
    let painted = screen.act(bisect(B::Mark {
        mark: BisectMark::Skip,
        rev: None,
    }));
    assert_shows(
        &painted,
        &[
            "Only skipped commits are left: the first bad commit is one of these 2:",
            "skipped",
            "End bisect",
        ],
    );
}

#[test]
fn a_bisect_started_from_the_terminal_shows_its_terms() {
    let mut backend = linear(8);
    backend.bisect_from_terminal("old", "new");
    let mut screen = Screen::open(backend);
    let painted = screen.frames(2);
    assert_shows(
        &painted,
        &[
            "Bisect in progress",
            "Mark a commit new (one that has the problem).",
            "“old” (good)",
            "“new” (bad)",
            "This bisect was started from the terminal with its own terms",
        ],
    );
    let painted = screen.click_on(&painted, "“new” (bad)", Primary);
    assert_shows(
        &painted,
        &["Mark a commit old (one without the problem).", "new"],
    );
}

#[test]
fn a_step_refused_for_local_changes_offers_stash_and_mark() {
    let mut backend = linear(8);
    backend.bisect_from_terminal("good", "bad");
    dirty(&mut backend, 8);
    let mut screen = Screen::open(backend);
    screen.act(bisect(B::Mark {
        mark: BisectMark::Bad,
        rev: None,
    }));
    let painted = screen.act(bisect(B::Mark {
        mark: BisectMark::Good,
        rev: Some(oid(1)),
    }));
    assert_shows(&painted, &["Bisect step refused", "f.txt", "Stash…"]);
    let painted = click_last(&mut screen, &painted, "Stash…", Primary);
    assert_shows(&painted, &["Stash and mark"]);
    let painted = screen.click_on(&painted, "Stash and mark", Primary);
    assert_shows(&painted, &["Changes stashed in stash@{0}.", "c4"]);
    let state = screen.repo().bisect.state().expect("bisect");
    assert_eq!(state.good, [oid(1)]);
}
