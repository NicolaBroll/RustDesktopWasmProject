use super::*;
use crate::test_util::oid;
use serde_json::json;

fn entry(path: &str, mode: u32, size: Option<u64>) -> TreeEntry {
    TreeEntry::new(RepoPath::from(path), mode, oid(7), size).expect("a valid mode")
}

fn answer(path: Option<&str>, entries: Vec<TreeEntry>) -> serde_json::Value {
    serde_json::to_value(RepoTreeResult {
        rev: oid(1),
        path: path.map(RepoPath::from),
        entries,
    })
    .unwrap()
}

fn names(browse: &Browse) -> Vec<String> {
    browse
        .rows()
        .iter()
        .map(|row| match row {
            Row::Entry { depth, entry, .. } => format!("{depth}:{}", entry.name),
            Row::Loading { depth } => format!("{depth}:…"),
            Row::Failed { depth, .. } => format!("{depth}:!"),
            Row::Empty { depth } => format!("{depth}:-"),
        })
        .collect()
}

#[test]
fn the_root_is_asked_for_once_and_folders_only_when_opened() {
    let mut tree = TreeBox::default();
    tree.open(oid(1));
    let wants = tree.want();
    assert_eq!(wants.len(), 1);
    assert_eq!(wants[0].command, TREE);
    assert_eq!(wants[0].params, json!({ "rev": oid(1).to_string() }));
    assert!(tree.want().is_empty(), "in flight: not asked again");
    assert_eq!(names(tree.browse().unwrap()), ["0:…"]);

    let root = vec![
        entry("src", 0o040000, None),
        entry("README.md", 0o100644, Some(12)),
        entry("link", 0o120000, Some(4)),
        entry("vendor", 0o160000, None),
    ];
    assert!(tree.receive(wants[0].seq, Ok(answer(None, root))));
    assert_eq!(
        names(tree.browse().unwrap()),
        ["0:src", "0:README.md", "0:link", "0:vendor"]
    );
    assert!(tree.want().is_empty());

    // Opening a folder asks for it; its rows come under it, one level deeper.
    tree.toggle(RepoPath::from("src"));
    assert!(tree.browse().unwrap().is_open(&RepoPath::from("src")));
    let wants = tree.want();
    assert_eq!(
        wants[0].params,
        json!({ "rev": oid(1).to_string(), "path": "src" })
    );
    assert_eq!(names(tree.browse().unwrap())[..2], ["0:src", "1:…"]);
    let src = vec![
        entry("src/bin", 0o040000, None),
        entry("src/lib.rs", 0o100644, Some(3)),
    ];
    assert!(tree.receive(wants[0].seq, Ok(answer(Some("src"), src))));
    assert_eq!(
        names(tree.browse().unwrap())[..3],
        ["0:src", "1:bin", "1:lib.rs"]
    );

    // Closed and opened again: nothing asked, the rows come back.
    tree.toggle(RepoPath::from("src"));
    assert_eq!(names(tree.browse().unwrap()).len(), 4);
    tree.toggle(RepoPath::from("src"));
    assert!(tree.want().is_empty());
    assert_eq!(names(tree.browse().unwrap()).len(), 6);
}

#[test]
fn a_failed_folder_shows_its_error_and_is_asked_again_on_retry() {
    let mut tree = TreeBox::default();
    tree.open(oid(1));
    let seq = tree.want()[0].seq;
    tree.receive(seq, Err("no such commit".into()));
    assert_eq!(names(tree.browse().unwrap()), ["0:!"]);
    assert!(tree.want().is_empty());
    tree.retry_folder(None);
    assert_eq!(tree.want().len(), 1);
}

#[test]
fn answers_of_a_closed_tree_or_another_commit_are_discarded_and_cancelled() {
    let mut tree = TreeBox::default();
    tree.open(oid(1));
    let first = tree.want()[0].seq;
    tree.sent(first, Ticket::for_test(9));
    // Another commit: the request of the first one is cancelled, its answer discarded.
    tree.open(oid(2));
    assert_eq!(tree.take_cancel(), [Ticket::for_test(9)]);
    assert!(!tree.receive(first, Ok(answer(None, Vec::new()))));
    let second = tree.want()[0].seq;
    assert!(tree.receive(second, Ok(answer(None, Vec::new()))));
    assert_eq!(names(tree.browse().unwrap()), ["0:-"]);
    // The same commit again keeps what was read.
    tree.open(oid(2));
    assert!(tree.want().is_empty());
    tree.close();
    assert!(tree.browse().is_none());
}

fn content(text: Option<&str>, mode: u32) -> FileContent {
    FileContent {
        path: RepoPath::from("src/main.rs"),
        rev: oid(1),
        mode,
        oid: oid(7),
        size: text.map_or(10, |t| t.len() as u64),
        binary: text.is_none(),
        truncated: false,
        text: text.map(str::to_owned),
        lossy: false,
        lfs_pointer: false,
    }
}

#[test]
fn a_file_is_read_once_and_split_in_lines() {
    let mut tree = TreeBox::default();
    tree.open_file(RepoPath::from("a.txt"));
    assert!(tree.file().is_none(), "only from a tree");
    tree.open(oid(1));
    tree.want();
    tree.open_file(RepoPath::from("src/main.rs"));
    let wants = tree.want();
    assert_eq!(wants.len(), 1);
    assert_eq!(wants[0].command, SHOW);
    assert_eq!(
        wants[0].params,
        json!({ "rev": oid(1).to_string(), "path": "src/main.rs" })
    );
    assert!(tree.file().unwrap().doc().is_none());
    let value = serde_json::to_value(content(Some("fn main() {\r\n\tlet x = 1;\n}\n"), 0o100644));
    assert!(tree.receive(wants[0].seq, Ok(value.unwrap())));
    let doc = tree.file().unwrap().doc().unwrap().unwrap();
    assert_eq!(doc.lines, ["fn main() {", "\tlet x = 1;", "}"]);
    assert_eq!(doc.number_width, 1);
    assert_eq!(doc.max_cols, 18);
    assert!(!doc.is_link());
    assert!(tree.want().is_empty());
    // Closing the file leaves the tree.
    tree.close_file();
    assert!(tree.file().is_none());
    assert!(tree.browse().is_some());
}

#[test]
fn binary_files_and_links_have_no_code() {
    let binary = FileDoc::new(content(None, 0o100644));
    assert!(binary.lines.is_empty());
    let link = FileDoc::new(content(Some("../target"), 0o120000));
    assert!(link.is_link());
    assert_eq!(link.lines, ["../target"]);
    assert!(link.colours.job(|| {}).is_none());
    let empty = FileDoc::new(content(Some(""), 0o100644));
    assert!(empty.lines.is_empty());
}

#[test]
fn a_failed_file_is_asked_again_on_retry() {
    let mut tree = TreeBox::default();
    tree.open(oid(1));
    tree.want();
    tree.open_file(RepoPath::from("a.txt"));
    let seq = tree.want()[0].seq;
    tree.receive(seq, Err("gone".into()));
    assert_eq!(tree.file().unwrap().doc().unwrap().unwrap_err(), "gone");
    assert!(tree.want().is_empty());
    tree.retry_file();
    assert_eq!(tree.want().len(), 1);
}
