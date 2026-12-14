//! `repo.reflog` (S71, `impl-docs/git/reading.md`): a page of the reflog of HEAD or of a ref,
//! to find again commits no ref holds any more (a reset or a deleted branch from the
//! terminal). Read only: the recovery goes through `branch.create {"name", "start": <id>}`,
//! `commit.checkout {"rev": <id>}` and `branch.reset {"target": <id>, "mode"}`.

use super::{Out, to_json};
use crate::{DEFAULT_REFLOG_LIMIT, EngineError, ReflogQuery, Session, check_reflog_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const ID: &str = "repo.reflog";

/// Parameters of `repo.reflog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepoReflogParams {
    /// `HEAD` (without), a branch, remote branch or tag by short name (`main`, `origin/main`:
    /// a branch wins over a tag with the same name) or a full name (`refs/heads/main`).
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Entries to skip from the newest.
    #[serde(default)]
    pub skip: usize,
    /// Maximum number of entries; without: 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// A page of the reflog: [`crate::ReflogPage`], `{"ref", "entries", "has_more"}`.
pub(super) fn repo_reflog(
    s: &mut Session,
    RepoReflogParams { name, skip, limit }: RepoReflogParams,
) -> Out {
    let name = name.unwrap_or_else(|| "HEAD".to_owned());
    if let Some(reason) = check_reflog_name(&name) {
        return Err(EngineError::InvalidParams { id: ID, reason });
    }
    let query = ReflogQuery {
        name,
        skip,
        limit: limit.unwrap_or(DEFAULT_REFLOG_LIMIT),
    };
    Ok(to_json(s.repo()?.reflog(&query)?))
}

#[cfg(test)]
#[path = "reflog_tests.rs"]
mod tests;
