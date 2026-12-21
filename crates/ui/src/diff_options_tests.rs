//! S66, the diff options drawn and clicked: the menu of the diff bar (each choice becomes a
//! setting and the open diff is read again with it), the mark and the disabled buttons with
//! whitespace ignored, lines staged from a diff with another context, and the options saved
//! and restored with the settings.

use super::*;
use crate::settings::{Context, Settings, Whitespace};
use crate::stage::Side;
use crate::{diff, lines};
use project_domain::{EntryKind, RepoPath, StatusEntry, TrackedInfo};
use project_engine::{CommitRequest, DiffOptions, DiffWhitespace, GitIndex, GitRead};

const FILE: &str = "code.rs";

/// Forty numbered lines, indented; `indent` shifts line 5 further to the right (more
/// whitespace where there was some: `git diff -b` hides it too), `change` rewrites line 30.
fn text(indent: bool, change: bool) -> String {
    (1..=40)
        .map(|n| match n {
            5 if indent => format!("{DEEPER}\n"),
            30 if change => "    line thirty\n".to_owned(),
            n => format!("    line {n}\n"),
        })
        .collect()
}

/// Line 5 with its new indentation.
const DEEPER: &str = "        line 5";

/// A repo with [`FILE`] committed and, in the working tree, a line only re-indented (line 5)
/// and one really changed (line 30): two hunks, far apart.
fn reindented() -> MemoryBackend {
    let file = RepoPath::from(FILE);
    let mut repo = MemoryBackend::new();
    repo.set_identity("Eva", "eva@example.com");
    repo.set_worktree_file(FILE, text(false, false));
    repo.set_entries(vec![StatusEntry {
        path: file.clone(),
        index: Change::Untracked,
        worktree: Change::Untracked,
        kind: EntryKind::Untracked,
    }]);
    repo.stage(std::slice::from_ref(&file)).unwrap();
    repo.commit(&CommitRequest::new("base")).unwrap();
    let committed = repo.show_commit("HEAD").unwrap().files[0].new_oid;
    repo.set_worktree_file(FILE, text(true, true));
    repo.set_entries(vec![StatusEntry {
        path: file,
        index: Change::Unmodified,
        worktree: Change::Modified,
        kind: EntryKind::Ordinary(TrackedInfo {
            submodule: None,
            mode_head: 0o100644,
            mode_index: 0o100644,
            mode_worktree: 0o100644,
            oid_head: committed,
            oid_index: committed,
        }),
    }]);
    repo
}

fn unstaged() -> DiffTarget {
    DiffTarget {
        source: DiffSource::Worktree,
        path: FILE.into(),
    }
}

/// The repo of [`reindented`] with the unstaged diff of [`FILE`] open.
fn open_diff() -> Screen {
    let mut screen = Screen::open(reindented());
    screen.act(A::SelectWorktree);
    screen.shows(
        A::Diff(diff::Action::Open(unstaged())),
        &["< Graph", "unstaged", "Click lines to select them"],
    );
    screen
}

impl Screen {
    /// The diff on screen.
    #[track_caller]
    fn doc(&self) -> &diff::DiffDoc {
        let (_, doc, _) = self.repo().diff.loaded().expect("a loaded diff");
        doc
    }

    /// Opens the options menu of the diff bar: its button is the "more" icon on the line of
    /// "< Graph".
    #[track_caller]
    fn open_options(&mut self) -> Vec<Painted> {
        let painted = self.frames(1);
        let back = painted.iter().find(|p| p.text == "< Graph").expect("bar");
        let button = painted
            .iter()
            .find(|p| p.text == crate::icons::MORE && (p.pos.y - back.pos.y).abs() < 8.0)
            .expect("the options button in the diff bar")
            .clone();
        self.click(button.pos + egui::vec2(4.0, 6.0), Primary)
    }

    /// Opens the menu and clicks its entry `text`.
    #[track_caller]
    fn choose(&mut self, text: &str) -> Vec<Painted> {
        let menu = self.open_options();
        self.click_on(&menu, text, Primary);
        self.frames(2)
    }
}

/// How many texts of `painted` contain `text`.
fn count(painted: &[Painted], text: &str) -> usize {
    painted.iter().filter(|p| p.text.contains(text)).count()
}

const REASON: &str = "Whitespace is ignored: show whitespace to stage by hunk or by line";

#[test]
fn the_menu_changes_the_settings_and_reads_the_diff_again() {
    let mut screen = open_diff();
    assert_eq!(screen.doc().options, DiffOptions::default());
    assert_eq!(screen.doc().diff.files[0].hunks.len(), 2);
    let menu = screen.open_options();
    assert_shows(
        &menu,
        &[
            "Ignore whitespace changes",
            "Ignore all whitespace",
            "Context lines",
            "3 lines",
            "10 lines",
            "25 lines",
            "Whole file",
        ],
    );
    screen.click(ELSEWHERE, Primary);

    // Each whitespace choice: the setting, and the diff the engine read with it (its answer
    // says so). The re-indented line is gone, the changed one stays.
    for (entry, setting, engine) in [
        (
            "Ignore whitespace changes",
            Whitespace::IgnoreChange,
            DiffWhitespace::IgnoreChange,
        ),
        (
            "Ignore all whitespace",
            Whitespace::IgnoreAll,
            DiffWhitespace::IgnoreAll,
        ),
    ] {
        let painted = screen.choose(entry);
        assert_eq!(screen.app.settings.diff_whitespace, setting, "{entry}");
        assert_eq!(screen.tab().diff_options.whitespace, engine);
        let doc = screen.doc();
        assert_eq!(doc.options.whitespace, engine, "{entry}: read again");
        assert!(!doc.partial);
        assert_eq!(doc.diff.files[0].hunks.len(), 1, "{entry}");
        assert_shows(&painted, &["Whitespace ignored", REASON, "line thirty"]);
        assert_eq!(count(&painted, DEEPER), 0, "{entry}");
    }
    // The ticked entry again: whitespace is shown, the mark goes away.
    let painted = screen.choose("Ignore all whitespace");
    assert_eq!(screen.app.settings.diff_whitespace, Whitespace::Show);
    assert_eq!(screen.doc().options, DiffOptions::default());
    assert!(screen.doc().partial);
    assert_eq!(count(&painted, "Whitespace ignored"), 0);
    assert_shows(&painted, &[DEEPER, "Click lines to select them"]);

    // Each context: the setting and the diff read with that many lines.
    for (entry, setting, lines, hunks) in [
        ("10 lines", Context::Ten, 10, 2),
        // Lines 5 and 30 are 24 lines apart: one hunk from 25 lines on.
        ("25 lines", Context::TwentyFive, 25, 1),
        (
            "Whole file",
            Context::WholeFile,
            DiffOptions::MAX_CONTEXT,
            1,
        ),
        ("3 lines", Context::Three, 3, 2),
    ] {
        let painted = screen.choose(entry);
        assert_eq!(screen.app.settings.diff_context, setting, "{entry}");
        let doc = screen.doc();
        assert_eq!(doc.options, DiffOptions::with_context(lines), "{entry}");
        assert_eq!(doc.diff.files[0].hunks.len(), hunks, "{entry}");
        assert!(
            doc.partial,
            "{entry}: whitespace shown, lines can be staged"
        );
        assert_eq!(count(&painted, "Whitespace ignored"), 0);
    }
    let whole = screen.choose("Whole file");
    assert_shows(&whole, &["    line 1", "@@ -1,40 +1,40 @@"]);
}

#[test]
fn whitespace_ignored_disables_hunks_and_lines_with_the_reason() {
    let mut screen = open_diff();
    let path = RepoPath::from(FILE);
    let painted = screen.choose("Ignore all whitespace");
    // The mark in the bar, the reason under it, the hunk buttons still there.
    assert_shows(
        &painted,
        &["Whitespace ignored", REASON, "Stage hunk", "Discard hunk…"],
    );
    assert_eq!(count(&painted, "Click lines to select them"), 0);
    // Disabled: clicking them writes nothing and opens no confirmation.
    screen.click_on(&painted, "Stage hunk", Primary);
    let painted = screen.frames(2);
    assert!(!screen.repo().stage.contains(Side::Staged, &path));
    screen.click_on(&painted, "Discard hunk…", Primary);
    assert!(screen.repo().discard.current().is_none());
    // Nor do the actions behind them, nor can a line be selected.
    screen.act(A::Lines(lines::Action::Hunk(0)));
    screen.act(A::Lines(lines::Action::DiscardHunk(0)));
    let row = (0..screen.doc().rows.len())
        .find(|&r| lines::selectable(screen.doc(), r))
        .expect("a changed row");
    let painted = screen.act(A::Lines(lines::Action::Select { row, shift: false }));
    assert!(screen.repo().diff.selection().unwrap().is_empty());
    assert!(!screen.repo().stage.contains(Side::Staged, &path));
    assert!(screen.repo().discard.current().is_none());
    assert_eq!(count(&painted, "Stage selected lines"), 0);
    // The pointer on the disabled button: its hint is the reason (once in the bar already).
    let button = painted
        .iter()
        .find(|p| p.text == "Stage hunk")
        .expect("button")
        .clone();
    screen.frame(vec![egui::Event::PointerMoved(
        button.pos + egui::vec2(4.0, 6.0),
    )]);
    let hovered = screen.frames(12);
    assert_eq!(count(&hovered, REASON), 2, "bar and hint");

    // Side by side: the same mark and reason, not the hint about the unified view.
    screen.app.settings.diff_split = true;
    let painted = screen.frames(2);
    assert_shows(&painted, &["Whitespace ignored", REASON, "Stage hunk"]);
    assert_eq!(count(&painted, "switch to the unified view"), 0);
    screen.click_on(&painted, "Stage hunk", Primary);
    assert!(!screen.repo().stage.contains(Side::Staged, &path));
    screen.app.settings.diff_split = false;

    // Only whitespace changed: the empty diff says what may be hidden.
    screen.act(A::Diff(diff::Action::Close));
    let mut repo = reindented();
    repo.set_worktree_file(FILE, text(true, false));
    let mut screen = Screen::open(repo);
    screen.act(A::SelectWorktree);
    screen.act(A::Diff(diff::Action::Open(unstaged())));
    let painted = screen.choose("Ignore whitespace changes");
    assert_shows(
        &painted,
        &[
            "Whitespace ignored",
            "No differences from the index to show while whitespace is ignored",
        ],
    );
    // The menu is still there to show whitespace again.
    let painted = screen.choose("Ignore whitespace changes");
    assert_shows(&painted, &[DEEPER, "Stage hunk"]);
}

/// The diffs of a commit and of the staged side are asked with the same options, and a tab
/// opened later too.
#[test]
fn every_diff_follows_the_options() {
    let mut screen = open_diff();
    screen.choose("Ignore whitespace changes");
    screen.choose("10 lines");
    let wanted = DiffOptions {
        whitespace: DiffWhitespace::IgnoreChange,
        context: 10,
    };
    assert_eq!(screen.doc().options, wanted);
    // A commit's diff: marked too, with no buttons to disable and no reason line.
    let head = screen.repo().list.selected_commit().map(|c| c.id);
    screen.act(A::Diff(diff::Action::Close));
    screen.act(A::Select(0));
    let head = head.or_else(|| screen.repo().list.selected_commit().map(|c| c.id));
    let commit = DiffTarget::commit(head.expect("the commit"), FILE.into());
    let painted = screen.shows(
        A::Diff(diff::Action::Open(commit)),
        &["in commit", "Whitespace ignored"],
    );
    assert_eq!(screen.doc().options, wanted);
    assert_eq!(count(&painted, REASON), 0);
    assert_eq!(count(&painted, "Stage hunk"), 0);
    // A window too narrow for the mark in the bar: it moves under it, never away, and the
    // counters stay clear of "< Graph".
    screen.size = egui::vec2(760.0, 520.0);
    let narrow = screen.frames(3);
    assert_eq!(count(&narrow, "Whitespace ignored"), 1);
    let back = narrow.iter().find(|p| p.text == "< Graph").expect("bar");
    let mark = narrow
        .iter()
        .find(|p| p.text == "Whitespace ignored")
        .expect("mark");
    assert!(mark.pos.y > back.pos.y + 12.0, "under the bar: {mark:?}");
    let bar: Vec<&Painted> = narrow
        .iter()
        .filter(|p| (p.pos.y - back.pos.y).abs() < 8.0 && p.pos.x > back.pos.x)
        .collect();
    assert!(
        bar.iter().all(|p| p.pos.x >= back.pos.x + back.width),
        "nothing over the back button: {bar:?}"
    );
    screen.size = egui::vec2(1280.0, 800.0);
    screen.frames(2);
    // Every tab has them, a new one from its start.
    assert!(screen.app.tabs.iter().all(|t| t.diff_options == wanted));
    assert_eq!(screen.app.new_tab().diff_options, wanted);
}

/// Lines staged from the diff shown with the whole file as context: the button of the bar
/// sends them with that context and the engine takes them.
#[test]
fn lines_are_staged_from_a_diff_with_the_whole_file() {
    for entry in ["10 lines", "Whole file"] {
        let mut screen = open_diff();
        let path = RepoPath::from(FILE);
        screen.choose(entry);
        let context = screen.doc().options.context;
        assert_ne!(context, DiffOptions::DEFAULT_CONTEXT);
        // The added line 30 ("line thirty"), wherever its row is with this context.
        let row = (0..screen.doc().rows.len())
            .filter(|&r| lines::selectable(screen.doc(), r))
            .last()
            .expect("a changed row");
        let painted = screen.shows(
            A::Lines(lines::Action::Select { row, shift: false }),
            &["Stage selected lines (1)"],
        );
        screen.click_on(&painted, "Stage selected lines (1)", Primary);
        screen.frames(3);
        let tab = screen.tab();
        assert!(tab.error.is_empty(), "{entry}: {}", tab.error);
        let repo = screen.repo();
        assert!(
            repo.write_error.is_none(),
            "{entry}: {:?}",
            repo.write_error
        );
        assert!(repo.stage.contains(Side::Staged, &path), "{entry}: staged");
        assert!(repo.stage.contains(Side::Unstaged, &path), "the rest stays");
        // The diff was read again, with the same context, and still allows more.
        assert_eq!(screen.doc().options.context, context);
        // A whole hunk too.
        let painted = screen.frames(1);
        screen.click_on(&painted, "Stage hunk", Primary);
        screen.frames(3);
        assert!(screen.tab().error.is_empty(), "{}", screen.tab().error);
        assert!(screen.repo().write_error.is_none());
    }
}

/// What eframe keeps between launches, in memory.
#[derive(Default)]
struct Kept(std::collections::HashMap<String, String>);

impl eframe::Storage for Kept {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

#[test]
fn the_options_are_saved_with_the_settings_and_restored_at_startup() {
    let mut screen = open_diff();
    screen.choose("Ignore all whitespace");
    screen.choose("25 lines");
    let mut storage = Kept::default();
    eframe::App::save(&mut screen.app, &mut storage);
    let saved = &storage.0[settings::KEY];
    assert!(
        saved.contains(r#"diff_whitespace:"ignore_all""#) && saved.contains("diff_context:25"),
        "{saved}"
    );

    // The next launch: the settings loaded from the storage reach the tabs before any diff
    // is asked, so the first one is already read with them.
    let loaded = Settings::load(Some(&storage), &egui::Context::default());
    assert_eq!(
        (loaded.diff_whitespace, loaded.diff_context),
        (Whitespace::IgnoreAll, Context::TwentyFive)
    );
    let mut next = Screen::open(reindented());
    let ctx = next.ctx.clone();
    next.app.set_settings(&ctx, loaded.clone(), Some(loaded));
    let wanted = DiffOptions {
        whitespace: DiffWhitespace::IgnoreAll,
        context: 25,
    };
    assert_eq!(next.tab().diff_options, wanted);
    next.act(A::SelectWorktree);
    next.shows(
        A::Diff(diff::Action::Open(unstaged())),
        &["Whitespace ignored", REASON],
    );
    assert_eq!(next.doc().options, wanted);
    // The menu shows them as chosen: clicking the ticked whitespace entry unticks it.
    next.choose("Ignore all whitespace");
    assert_eq!(next.app.settings.diff_whitespace, Whitespace::Show);

    // A save with values this version does not know: the defaults, the rest kept.
    for stored in [
        r#"(theme:"dark",diff_whitespace:"ignore_tabs",diff_context:7)"#,
        r#"(theme:"dark",diff_whitespace:"",diff_context:100001)"#,
        r#"(theme:"dark",diff_context:0)"#,
    ] {
        let mut storage = Kept::default();
        eframe::Storage::set_string(&mut storage, settings::KEY, stored.to_owned());
        let loaded = Settings::load(Some(&storage), &egui::Context::default());
        assert_eq!(loaded.diff_options(), DiffOptions::default(), "{stored}");
        assert_eq!(loaded.theme, settings::Theme::Dark, "{stored}");
    }
}
