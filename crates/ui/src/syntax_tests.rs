use super::*;
use crate::diff::display_line;

/// Colours `lines` of a file called `name` as one sequence, in the calling thread.
fn coloured(name: &str, lines: &[&str]) -> Vec<Option<Vec<Span>>> {
    let colours = Colours::of_file(name, lines.iter().map(|l| (*l).to_owned()));
    let job = colours.job(|| {}).expect("a job");
    job();
    assert!(colours.is_ready());
    (0..lines.len())
        .map(|l| colours.line(0, l).map(<[Span]>::to_vec))
        .collect()
}

/// The text of `line` covered by runs of `class`.
fn texts(line: &str, spans: &[Span], class: Class) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    spans
        .iter()
        .filter(|(_, c)| *c == class)
        .map(|(r, _)| chars[r.clone()].iter().collect())
        .collect()
}

#[test]
fn the_language_comes_from_the_file_name() {
    assert_eq!(language_name("src/main.rs"), Some("Rust"));
    assert_eq!(language_name("a/b/script.py"), Some("Python"));
    assert_eq!(language_name("index.js"), Some("JavaScript"));
    assert_eq!(language_name("Makefile"), Some("Makefile"));
    assert_eq!(language_name("lib/x.cpp"), Some("C++"));
    assert_eq!(language_name("TOOL.PY"), Some("Python"));
    assert_eq!(language_name("README.md"), Some("Markdown"));
    // The extension of a folder does not count, nor does an unknown one.
    assert_eq!(language_name("dir.rs/notes"), None);
    assert_eq!(language_name("notes.txt"), None);
    assert_eq!(language_name("data.unknownext"), None);
    assert_eq!(language_name("LICENSE"), None);
}

#[test]
fn keywords_strings_comments_and_numbers_get_their_class() {
    let line = r#"fn main() { let s = "hi"; // note"#;
    let out = coloured("main.rs", &[line, "let n = 42;"]);
    let spans = out[0].as_deref().expect("coloured");
    assert_eq!(texts(line, spans, Class::Keyword), ["fn", "let"]);
    assert_eq!(texts(line, spans, Class::Function), ["main"]);
    assert_eq!(texts(line, spans, Class::String), [r#""hi""#]);
    assert_eq!(texts(line, spans, Class::Comment), ["// note"]);
    let second = out[1].as_deref().expect("coloured");
    assert_eq!(texts("let n = 42;", second, Class::Constant), ["42"]);
}

#[test]
fn a_file_in_no_known_language_stays_plain() {
    let colours = Colours::of_file("notes.txt", ["fn main() {}".to_owned()]);
    colours.job(|| {}).expect("a job")();
    assert!(colours.is_ready());
    assert_eq!(colours.line(0, 0), None);
}

#[test]
fn each_sequence_starts_from_a_fresh_state() {
    // The old side opens a block comment that it never closes: the new side, coloured on its
    // own, is not inside it.
    let old = Sequence {
        part: 0,
        lines: vec![
            (Some(0), "/* open".to_owned()),
            (Some(1), "still comment".to_owned()),
        ],
    };
    let new = Sequence {
        part: 0,
        lines: vec![(Some(2), "let x = 1;".to_owned())],
    };
    let colours = Colours::new("a.rs", &[3], vec![old, new]);
    colours.job(|| {}).expect("a job")();
    let comment = |l| texts_of(&colours, l, Class::Comment);
    assert_eq!(comment(1), ["still comment"]);
    assert_eq!(texts_of(&colours, 2, Class::Keyword), ["let"]);
    assert!(comment(2).is_empty());
}

fn texts_of(colours: &Colours, line: usize, class: Class) -> Vec<String> {
    let text = ["/* open", "still comment", "let x = 1;"][line];
    texts(text, colours.line(0, line).unwrap_or_default(), class)
}

#[test]
fn long_lines_and_large_files_stay_plain() {
    let long = format!("let s = \"{}\";", "x".repeat(MAX_LINE_BYTES));
    let out = coloured("a.rs", &[&long, "let y = 2;"]);
    assert_eq!(out[0], None, "the long line is plain");
    assert!(out[1].is_some(), "the next one is coloured");

    let line = "x".repeat(1000);
    let many = (MAX_TEXT_BYTES / line.len()) + 1;
    let big = Colours::of_file("a.rs", std::iter::repeat_n(line, many));
    assert!(big.job(|| {}).is_none(), "no job for a large file");
    assert!(!big.is_ready());
}

#[test]
fn the_job_is_handed_out_once_and_calls_back() {
    let colours = Colours::of_file("a.rs", ["let a = 1;".to_owned()]);
    let called = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&called);
    let job = colours.job(move || flag.store(true, Ordering::Release));
    assert!(!colours.is_ready());
    assert!(colours.job(|| {}).is_none(), "already taken");
    assert_eq!(colours.line(0, 0), None, "plain until the job runs");
    job.expect("a job")();
    assert!(called.load(Ordering::Acquire));
    assert!(colours.line(0, 0).is_some());
    // A clone shares the colours; two documents compare equal whatever their colours.
    assert!(colours.clone().is_ready());
    assert_eq!(colours, Colours::default());
}

#[test]
fn a_job_whose_document_is_gone_ends_without_keeping_it() {
    let colours = Colours::of_file("a.rs", (0..1000).map(|i| format!("let a{i} = {i};")));
    let job = colours.job(|| {}).expect("a job");
    let probe = Arc::downgrade(&colours.0);
    drop(colours);
    job();
    assert!(probe.upgrade().is_none(), "nothing kept");
}

#[test]
fn tabs_and_control_characters_move_the_columns() {
    let line = "\tlet\x1bx = 1;";
    let out = coloured("a.rs", &[line]);
    let spans = out[0].as_deref().expect("coloured");
    // The tab takes 4 columns, the escape 2 (`^[`).
    assert!(spans.contains(&(4..7, Class::Keyword)), "{spans:?}");
    let shown = display_line(line);
    let pieces = pieces(&shown, spans);
    assert!(
        pieces.contains(&("let", Tint::Code(Class::Keyword))),
        "{pieces:?}"
    );
    assert!(pieces.contains(&("^[", Tint::Weak)), "{pieces:?}");
    let joined: String = pieces.iter().map(|(t, _)| *t).collect();
    let whole: String = shown.spans.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(joined, whole);
}

#[test]
fn pieces_without_spans_are_the_plain_line() {
    let shown = display_line("a\rb");
    assert_eq!(
        pieces(&shown, &[]),
        [("a", Tint::Plain), ("^M", Tint::Weak), ("b", Tint::Plain)]
    );
    // A run that ends inside a multi-byte text.
    let shown = display_line("été x");
    let spans = [(1..3, Class::String)];
    assert_eq!(
        pieces(&shown, &spans),
        [
            ("é", Tint::Plain),
            ("té", Tint::Code(Class::String)),
            (" x", Tint::Plain)
        ]
    );
}

/// How long the grammars take to load and a file to colour (run in release:
/// `cargo test --release -p project-ui colouring_speed -- --ignored --nocapture`).
#[test]
#[ignore = "a measure: run in release"]
fn colouring_speed() {
    use std::time::Instant;
    let t = Instant::now();
    let _ = syntaxes();
    println!(
        "grammars loaded in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    for (name, n) in [
        ("a.rs", 10_000),
        ("a.py", 10_000),
        ("a.js", 10_000),
        ("a.c", 10_000),
    ] {
        let lines = (0..n).map(|i| {
            format!("    let value_{i} = compute(&input[{i}], \"text {i}\", 0x{i:x}); // step {i}")
        });
        let colours = Colours::of_file(name, lines);
        let t = Instant::now();
        colours.job(|| {}).expect("a job")();
        println!(
            "{name}: {n} lines coloured in {:.0} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
