//! `repo.reflog` on the [`CliBackend`] (S71, `impl-docs/git/reading.md`).
//!
//! The ref: `HEAD`, or the first of [`ReflogQuery::candidates`] that `git for-each-ref` lists
//! (none: [`EngineError::UnknownRev`]). `git reflog exists` first: without a reflog `git log
//! -g` would not be empty (for HEAD it shows the branch's reflog under HEAD's name), so the
//! page is. An unborn HEAD lists nothing (`log -g HEAD` refuses it).
//!
//! The page: `git log --walk-reflogs` with `--skip`/`--max-count` (they count the entries
//! listed), one entry past the page for `has_more` and the `previous` of the last. Twice: once
//! with git's default date mode, where `%gD` is `<ref>@{<n>}` (the number of the entry, the
//! same even when git leaves out an entry whose value is not a commit), once with
//! `--date=unix`, where `%gD` is `<ref>@{<seconds>}`, the time of the entry (no other
//! placeholder gives it: `%cd` is the commit's). The two runs must list the same entries
//! (`%H`, `%gs`); a reflog that moved between them is read again (at most [`ATTEMPTS`]
//! times). `%gs` (the reflog message) and `%s` never hold a newline: git writes reflog
//! messages on one line and `%s` joins the subject's lines, so one entry per line with
//! NUL-separated fields. `log.date` in the configuration does not change `%gD` (only an
//! explicit `--date` does).
//!
//! `on_a_ref`: the commits not reachable from `--branches --tags --remotes`
//! ([`CliBackend::not_held`], the same rule as `held_elsewhere` of `backup.list`).

use super::CliBackend;
use project_domain::Oid;
use project_engine::{EngineError, RawReflogEntry, ReflogPage, ReflogQuery, reflog_page};
use std::collections::BTreeSet;

/// Reads of a reflog that changes between the two runs before giving up.
const ATTEMPTS: usize = 3;

/// A line of `log -g`: `<ref>@{<n or seconds>}`, id, reflog message, subject.
struct Line {
    selector_value: String,
    id: Oid,
    message: String,
    subject: String,
}

impl CliBackend {
    /// [`GitRead::reflog`](project_engine::GitRead::reflog).
    pub(super) fn read_reflog(&self, query: &ReflogQuery) -> Result<ReflogPage, EngineError> {
        let name = self.reflog_ref(query)?;
        let empty = || ReflogPage {
            name: name.clone(),
            entries: Vec::new(),
            has_more: false,
        };
        if name == "HEAD" && self.resolve("HEAD")?.is_none() {
            return Ok(empty());
        }
        let exists = self
            .git
            .output(Some(&self.workdir), &["reflog", "exists", "--", &name])?;
        if !exists.status.success() {
            if exists.status.code() == Some(1) {
                return Ok(empty());
            }
            return Err(crate::command::failure(&["reflog", "exists"], &exists));
        }
        let count = query.limit.saturating_add(1);
        for _ in 0..ATTEMPTS {
            let numbered = self.walk(&name, query.skip, count, false)?;
            let dated = self.walk(&name, query.skip, count, true)?;
            let same = numbered.len() == dated.len()
                && numbered
                    .iter()
                    .zip(&dated)
                    .all(|(a, b)| a.id == b.id && a.message == b.message);
            if !same {
                continue;
            }
            let raw = numbered
                .into_iter()
                .zip(dated)
                .map(|(line, dated)| {
                    Ok(RawReflogEntry {
                        index: number(&line.selector_value)?,
                        date: number(&dated.selector_value)?,
                        id: line.id,
                        message: line.message,
                        subject: line.subject,
                    })
                })
                .collect::<Result<Vec<_>, EngineError>>()?;
            let ids: BTreeSet<Oid> = raw.iter().take(query.limit).map(|e| e.id).collect();
            let not_held = self.not_held(&ids)?;
            return Ok(reflog_page(&name, raw, query.limit, |id| {
                !not_held.contains(id)
            }));
        }
        Err(EngineError::GitWithReason {
            command: "log --walk-reflogs".to_owned(),
            reason: msg!("engine-reflog-moving", name = name),
        })
    }

    /// The full name of the reflog to read: `HEAD` or the first candidate that exists.
    fn reflog_ref(&self, query: &ReflogQuery) -> Result<String, EngineError> {
        let candidates = query.candidates();
        if candidates == ["HEAD"] {
            return Ok("HEAD".to_owned());
        }
        // Each candidate starts with `refs/` (never an option); a pattern also matches the
        // refs below it, so only exact names count.
        let mut args = vec!["for-each-ref", "--format=%(refname)"];
        args.extend(candidates.iter().map(String::as_str));
        let out = self.run(&args)?;
        let found: BTreeSet<&[u8]> = out
            .split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .collect();
        candidates
            .into_iter()
            .find(|c| found.contains(c.as_bytes()))
            .ok_or_else(|| EngineError::UnknownRev(query.name.clone()))
    }

    /// `count` entries of the reflog of `name` from `skip`, with `<ref>@{<n>}` or, with
    /// `dates`, `<ref>@{<seconds>}`.
    fn walk(
        &self,
        name: &str,
        skip: usize,
        count: usize,
        dates: bool,
    ) -> Result<Vec<Line>, EngineError> {
        let skip = format!("--skip={skip}");
        let count = format!("--max-count={count}");
        let mut args = vec![
            "--no-replace-objects",
            "--no-optional-locks",
            "log",
            "--walk-reflogs",
            "--no-color",
            "--format=%gD%x00%H%x00%gs%x00%s",
            &skip,
            &count,
        ];
        if dates {
            args.push("--date=unix");
        }
        args.extend(["--end-of-options", name, "--"]);
        let out = self.run(&args)?;
        out.split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|line| {
                let fields: Vec<&[u8]> = line.splitn(4, |&b| b == 0).collect();
                let unexpected = || EngineError::GitWithReason {
                    command: "log --walk-reflogs".to_owned(),
                    reason: msg!(
                        "engine-git-unexpected-output",
                        output = String::from_utf8_lossy(line)
                    ),
                };
                let [selector, id, message, subject] = fields[..] else {
                    return Err(unexpected());
                };
                // `<ref>@{<value>}`: the value after the last `@{`.
                let selector = String::from_utf8_lossy(selector);
                let value = selector
                    .rsplit_once("@{")
                    .and_then(|(_, v)| v.strip_suffix('}'))
                    .ok_or_else(unexpected)?;
                Ok(Line {
                    selector_value: value.to_owned(),
                    id: Oid::from_hex(id)?,
                    message: String::from_utf8_lossy(message).into_owned(),
                    subject: String::from_utf8_lossy(subject).into_owned(),
                })
            })
            .collect()
    }
}

/// The number in `@{<n>}`.
fn number<T: std::str::FromStr>(value: &str) -> Result<T, EngineError> {
    value.parse().map_err(|_| EngineError::GitWithReason {
        command: "log --walk-reflogs".to_owned(),
        reason: msg!("engine-git-unexpected-output", output = value),
    })
}
