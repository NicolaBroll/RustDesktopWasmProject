//! Files at a revision on the [`CliBackend`] (S69; contract in `impl-docs/git/reading.md`,
//! "Files at a revision", and `impl-docs/git/discard.md`, "Restoring a file from a revision").
//!
//! Reads, per §5 (no lock, nothing written):
//!
//! - an entry: `git --literal-pathspecs ls-tree -z --long --full-tree --end-of-options <oid> --
//!   <path>` (not recursive: a folder is one entry); the entries of a folder: the same with
//!   `<path>/`; the root: without `--` and path (with `--literal-pathspecs`, a `--` followed by
//!   nothing lists nothing). Paths come back as bytes (`-z`);
//! - a blob: `git cat-file blob <oid>` (the id was read from the tree: hexadecimal), at most
//!   `max_bytes` of it read ([`Git::run_head`](crate::command::Git)); no `--filters`, no
//!   `--textconv`, so no smudge filter, no line-ending conversion, no Git LFS download.
//!
//! `file.restore`, in this order, and nothing is written if a step fails:
//!
//! 1. the path: [`check_restore_path`] (no `.git` folder in its NTFS or HFS+ forms, no `\\`,
//!    control character or, on Windows, `:`) and, joined to the worktree, only normal
//!    components (no root, drive prefix or `..`): the write goes through `std::fs`, not through
//!    git's own path checks; the entry at `rev` ([`restore_source`]); `index.lock` → [`EngineError::IndexLocked`]
//!    (another git process is at work); status without fsmonitor; the index (`ls-files -v -s`):
//!    a gitlink at the path or above it, or a path flagged `--assume-unchanged` /
//!    `--skip-worktree` (git does not look at the worktree, sparse checkout) → refused; every
//!    folder on the path a real folder and the path not a folder
//!    ([`CliBackend::check_real_dirs`]); what is on disk (`lstat`: a regular file or a link,
//!    anything else is refused). The file's bytes are **never read into memory**: sizes,
//!    `hash-object --no-filters -- <path>` (git reads the file) and streamed comparisons;
//! 2. [`restore_local_state`]: `clean` only if the status does not list the path **and** the
//!    file on disk is exactly what git writes from the index entry: without checkout conversions
//!    for the path (`check-attr filter text eol crlf ident working-tree-encoding`, and
//!    `core.autocrlf`) a size comparison and then the blob id of the bytes; with them the output
//!    of `cat-file --filters --path=<path>` streamed against the file (so the plan runs the
//!    user's smudge filters, Git LFS included). `core.symlinks=false` (a link checked out as a
//!    file with the target) and `core.fileMode=false` (the executable bit on disk does not
//!    count: the index mode does) are followed as git does; the plan must be the confirmed
//!    one ([`check_same_restore_plan`]);
//! 3. backup when `modified`/`untracked`: the exact bytes (`hash-object -w --no-filters`) and
//!    mode (a link: its target, `120000`) in a commit with only the file (temporary index, fixed
//!    identity, never signed), held by a new ref `refs/project/backup/discard-...`; verified
//!    with `ls-tree`;
//! 4. check: the folders again, and the file on disk still the one saved (same kind and
//!    size, and its bytes hash to the backup blob; for `clean` still clean, for `absent` still
//!    absent), otherwise refused (the backup ref stays, harmless); repeated in step 5 after the
//!    temporary file is written and right before the rename (a filter can take minutes: an
//!    editor save meanwhile is not overwritten, the temporary file is removed);
//! 5. the **atomic write**: the bytes git checks out for the blob at that path (`cat-file
//!    --filters --path=<path> <blob>`, the same conversion `git restore` applies: smudge and
//!    process filters, `text`/`eol`/`core.autocrlf`, `ident`, `working-tree-encoding`) are
//!    streamed into a new temporary file in the same folder (`create_new`; permissions `0777` or
//!    `0666` minus the umask by the mode at `rev`, as git does), synced, then renamed over the
//!    path; a link is created as a link at the temporary name (with `core.symlinks=false` a file
//!    with the target) and renamed. Missing folders are created (each checked to be a real
//!    folder). Whoever looks sees the old file or the new one, never none: if the process dies
//!    only a stray `.project-*.tmp` may remain (untracked, not ignored: the same name as the
//!    other atomic writes of the project). A failure removes the temporary file and names
//!    the backup. `git restore` itself is not used: it skips a file whose index entry is up to
//!    date with the id it would write even when the bytes on disk differ (a `clean` filter that
//!    does not round-trip), which would have required deleting the file first;
//! 6. afterwards: the file on disk must have the kind and size written, otherwise a warning; the
//!    index is never touched (a changed entry is a warning).

use super::CliBackend;
use crate::command::os_from_bytes;
use project_domain::{Oid, RepoPath};
use project_engine::{
    EngineError, FileRestoreOutcome, FileRestorePlan, Message, TreeEntry, check_restore_path,
    check_same_restore_plan, restore_local_state, restore_source, restore_submodule_here,
};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

const LINK: u32 = 0o120000;
const GITLINK: u32 = 0o160000;
const BACKUP_MESSAGE: &str = "project: backup of the file before file.restore";

/// What is at the path on disk, as git sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Disk {
    /// A symbolic link and its target.
    Link(Vec<u8>),
    /// A regular file: the git mode (`100644`/`100755`, the index mode with
    /// `core.fileMode=false`, `120000` for a link checked out as a file with
    /// `core.symlinks=false`) and its size.
    File { mode: u32, size: u64 },
}

/// `core.symlinks` and `core.fileMode`, as git reads them.
#[derive(Debug, Clone, Copy)]
struct CheckoutConfig {
    symlinks: bool,
    file_mode: bool,
}

/// What `file.restore` read before writing: the plan, the index entry (mode, id) and what is on
/// disk.
struct Seen {
    plan: FileRestorePlan,
    index: Option<(u32, Oid)>,
    disk: Option<Disk>,
    config: CheckoutConfig,
}

impl CliBackend {
    /// `ls-tree --long` of `rev` at `path` (the root's entries if `None`; with `children` the
    /// entries of the folder `path`).
    fn ls_tree_long(
        &self,
        rev: &Oid,
        path: Option<&RepoPath>,
        children: bool,
    ) -> Result<Vec<TreeEntry>, EngineError> {
        let hex = rev.to_string();
        let args = [
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "--long",
            "--full-tree",
            "--end-of-options",
            &hex,
            "--",
        ];
        let os: Vec<OsString> = path
            .map(|p| {
                let mut bytes = p.as_bytes().to_vec();
                if children {
                    bytes.push(b'/');
                }
                os_from_bytes(&bytes)
            })
            .into_iter()
            .collect();
        let os: Vec<&OsStr> = os.iter().map(OsString::as_os_str).collect();
        // Without a path no `--`: `--literal-pathspecs ls-tree <tree> --` alone lists nothing.
        let args = if os.is_empty() {
            &args[..args.len() - 1]
        } else {
            &args[..]
        };
        let out = self.git.run_with_paths(Some(&self.workdir), args, &os)?;
        let mut entries = Vec::new();
        for record in out.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            // `<mode> <type> <id> <size padded with spaces>\t<path>`
            let bad = || super::failure_text(&args[1..], record);
            let tab = record.iter().position(|&b| b == b'\t').ok_or_else(bad)?;
            let mut fields = record[..tab]
                .split(|&b| b == b' ')
                .filter(|f| !f.is_empty());
            let (Some(mode), Some(_), Some(oid), Some(size), None) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                return Err(bad());
            };
            let mode = std::str::from_utf8(mode)
                .ok()
                .and_then(|m| u32::from_str_radix(m, 8).ok())
                .ok_or_else(bad)?;
            let size = std::str::from_utf8(size).ok().and_then(|s| s.parse().ok());
            let path = RepoPath::from_bytes(&record[tab + 1..]);
            entries.push(TreeEntry::new(path, mode, Oid::from_hex(oid)?, size).ok_or_else(bad)?);
        }
        Ok(entries)
    }

    /// [`GitRead::tree_entry`](project_engine::GitRead::tree_entry).
    pub(super) fn tree_entry_at(
        &self,
        rev: &Oid,
        path: &RepoPath,
    ) -> Result<Option<TreeEntry>, EngineError> {
        Ok(self
            .ls_tree_long(rev, Some(path), false)?
            .into_iter()
            .find(|e| e.path == *path))
    }

    /// [`GitRead::tree`](project_engine::GitRead::tree).
    pub(super) fn tree_at_rev(
        &self,
        rev: &Oid,
        path: Option<&RepoPath>,
    ) -> Result<Vec<TreeEntry>, EngineError> {
        self.ls_tree_long(rev, path, true)
    }

    /// [`GitRead::blob_head`](project_engine::GitRead::blob_head).
    pub(super) fn read_blob_head(&self, oid: &Oid, max_bytes: u64) -> Result<Vec<u8>, EngineError> {
        let hex = oid.to_string();
        self.git
            .run_head(Some(&self.workdir), &["cat-file", "blob", &hex], max_bytes)
    }

    /// A boolean configuration value (`git config --bool --get`); `default` if unset or invalid.
    fn config_bool(&self, key: &str, default: bool) -> bool {
        match self
            .git
            .output(Some(&self.workdir), &["config", "--bool", "--get", key])
        {
            Ok(out) if out.status.success() => match out.stdout.trim_ascii() {
                b"true" => true,
                b"false" => false,
                _ => default,
            },
            _ => default,
        }
    }

    fn checkout_config(&self) -> CheckoutConfig {
        CheckoutConfig {
            symlinks: self.config_bool("core.symlinks", true),
            // Without an executable bit on disk git keeps the index mode.
            file_mode: cfg!(unix) && self.config_bool("core.fileMode", true),
        }
    }

    /// What is at `path` (`lstat`, no content read), `None` if nothing; a folder or a special
    /// file is refused. `index_mode` and `config` give the mode as git sees it.
    fn disk_entry(
        &self,
        path: &RepoPath,
        index_mode: Option<u32>,
        config: CheckoutConfig,
    ) -> Result<Option<Disk>, EngineError> {
        let full = self.worktree_path(path);
        let meta = match std::fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(path, e)),
        };
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&full).map_err(|e| unreadable(path, e))?;
            return Ok(Some(Disk::Link(super::discard::os_bytes(
                target.as_os_str(),
            ))));
        }
        if !meta.is_file() {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-not-a-file",
                path = path
            )));
        }
        let mode = match index_mode {
            Some(LINK) if !config.symlinks => LINK,
            Some(m @ (REGULAR | EXECUTABLE)) if !config.file_mode => m,
            _ if !config.file_mode => REGULAR,
            _ => super::clean::file_mode(&meta),
        };
        Ok(Some(Disk::File {
            mode,
            size: meta.len(),
        }))
    }

    /// The blob id of the bytes of the file `path` without filters (`hash-object --no-filters`,
    /// git reads the file); with `write` the blob is saved.
    fn hash_file(&self, path: &RepoPath, write: bool) -> Result<Oid, EngineError> {
        let mut args = vec!["hash-object", "--no-filters"];
        if write {
            args.push("-w");
        }
        args.push("--");
        let os = os_from_bytes(path.as_bytes());
        let out = self
            .git
            .run_with_paths(Some(&self.workdir), &args, &[os.as_os_str()])?;
        Ok(Oid::from_hex(out.trim_ascii_end())?)
    }

    /// The size of blob `oid` (`cat-file -s`).
    fn blob_size(&self, oid: &Oid) -> Result<u64, EngineError> {
        let out = self.run(&["cat-file", "-s", &oid.to_string()])?;
        String::from_utf8_lossy(out.trim_ascii_end())
            .parse()
            .map_err(|_| super::failure_text(&["cat-file", "-s"], &out))
    }

    /// The arguments of `cat-file --filters --path=<path> <oid>`.
    fn filters_args(path: &RepoPath, oid: &Oid) -> [OsString; 4] {
        let mut arg = OsString::from("--path=");
        arg.push(os_from_bytes(path.as_bytes()));
        [
            "cat-file".into(),
            "--filters".into(),
            arg,
            oid.to_string().into(),
        ]
    }

    /// Whether checking out `path` may change the blob's bytes: a `filter`, `ident` or
    /// `working-tree-encoding` attribute, a `text`/`eol`/`crlf` attribute that is not unset, or
    /// no `text` attribute with `core.autocrlf=true`.
    fn checkout_converts(&self, path: &RepoPath) -> Result<bool, EngineError> {
        let args = [
            "check-attr",
            "-z",
            "filter",
            "text",
            "eol",
            "crlf",
            "ident",
            "working-tree-encoding",
            "--",
        ];
        let os = os_from_bytes(path.as_bytes());
        let out = self
            .git
            .run_with_paths(Some(&self.workdir), &args, &[os.as_os_str()])?;
        // `<path>\0<attribute>\0<value>\0` per attribute.
        let fields: Vec<&[u8]> = out.split(|&b| b == 0).collect();
        // `-text` (also through `binary`) or `-crlf`: no line-ending conversion whatever
        // `core.autocrlf` says.
        let mut binary = false;
        for record in fields.chunks(3) {
            let [_, attr, value] = record else {
                continue;
            };
            match *value {
                b"unspecified" => {}
                b"unset" => binary |= matches!(*attr, b"text" | b"crlf"),
                _ => return Ok(true),
            }
        }
        Ok(!binary && self.config_bool("core.autocrlf", false))
    }

    /// True if what is on disk at `path` is exactly what git writes for the index entry
    /// `entry`, without reading the file into memory (see the module documentation, step 2).
    fn is_checkout_of(
        &self,
        path: &RepoPath,
        entry: &(u32, Oid),
        disk: &Disk,
        config: CheckoutConfig,
    ) -> Result<bool, EngineError> {
        let (mode, oid) = entry;
        match (disk, *mode) {
            (Disk::Link(target), LINK) => Ok(config.symlinks
                && self.blob_size(oid)? == target.len() as u64
                && self.blob(oid)? == *target),
            // A link checked out as a file (`core.symlinks=false`): its content is the blob.
            (Disk::File { mode: LINK, size }, LINK) => {
                Ok(self.blob_size(oid)? == *size && self.hash_file(path, false)? == *oid)
            }
            (Disk::File { size, .. }, REGULAR | EXECUTABLE) => {
                if !self.checkout_converts(path)? {
                    return Ok(
                        self.blob_size(oid)? == *size && self.hash_file(path, false)? == *oid
                    );
                }
                self.same_as_filtered(path, oid)
            }
            _ => Ok(false),
        }
    }

    /// The output of `cat-file --filters` for `oid` at `path`, streamed against the file.
    fn same_as_filtered(&self, path: &RepoPath, oid: &Oid) -> Result<bool, EngineError> {
        use std::io::Read;
        let mut file =
            std::fs::File::open(self.worktree_path(path)).map_err(|e| unreadable(path, e))?;
        let mut same = true;
        let mut mine = Vec::new();
        let args = Self::filters_args(path, oid);
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        let complete = self
            .git
            .stream_stdout(Some(&self.workdir), &args, |chunk| {
                mine.resize(chunk.len(), 0);
                let mut read = 0;
                while read < chunk.len() {
                    match file.read(&mut mine[read..])? {
                        0 => break,
                        n => read += n,
                    }
                }
                same = read == chunk.len() && mine[..] == *chunk;
                Ok(same)
            })?;
        if !complete || !same {
            return Ok(false);
        }
        // And nothing more in the file.
        let mut rest = [0u8; 1];
        Ok(file.read(&mut rest).map_err(|e| unreadable(path, e))? == 0)
    }

    /// Steps 1 and 2 of the module documentation.
    fn restore_seen(&self, path: &RepoPath, rev: &Oid) -> Result<Seen, EngineError> {
        check_restore_path(path)?;
        check_inside_workdir(path)?;
        let source = restore_source(path, rev, self.tree_entry_at(rev, path)?)?;
        self.check_index_unlocked()?;
        let status = self.status_for_write()?;
        let listing = self.index_listing()?;
        let bytes = path.as_bytes();
        let above = bytes
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'/')
            .map(|(i, _)| RepoPath::from_bytes(&bytes[..i]));
        for dir in above {
            if listing.get(&dir).is_some_and(|e| e.mode == GITLINK) {
                return Err(restore_submodule_here(path));
            }
        }
        let index = listing.get(path);
        if index.is_some_and(|e| e.tag.is_ascii_lowercase() || e.tag == b'S') {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-hidden",
                path = path
            )));
        }
        let index = index.map(|e| (e.mode, e.oid));
        if index.is_some_and(|e| e.0 == GITLINK) {
            return Err(restore_submodule_here(path));
        }
        self.check_real_dirs(std::slice::from_ref(path))?;
        let config = self.checkout_config();
        let disk = self.disk_entry(path, index.map(|e| e.0), config)?;
        // The status first: a file it lists is modified whatever its bytes.
        let listed = status.entries.iter().any(|e| e.path == *path);
        let same_as_index = match (&index, &disk) {
            (Some(entry), Some(disk)) if !listed => {
                self.is_checkout_of(path, entry, disk, config)?
            }
            _ => true,
        };
        let local = restore_local_state(
            &status,
            path,
            index.map(|e| e.0),
            disk.is_some(),
            same_as_index,
        )?;
        Ok(Seen {
            plan: FileRestorePlan {
                path: path.clone(),
                rev: *rev,
                mode: source.mode,
                oid: source.oid,
                local,
            },
            index,
            disk,
            config,
        })
    }

    /// [`GitIndex::restore_file_plan`](project_engine::GitIndex::restore_file_plan).
    pub(super) fn plan_restore_file(
        &self,
        path: &RepoPath,
        rev: &Oid,
    ) -> Result<FileRestorePlan, EngineError> {
        Ok(self.restore_seen(path, rev)?.plan)
    }

    /// [`GitIndex::restore_file`](project_engine::GitIndex::restore_file).
    pub(super) fn restore_file_from(
        &mut self,
        confirmed: &FileRestorePlan,
    ) -> Result<FileRestoreOutcome, EngineError> {
        let path = &confirmed.path;
        let seen = self.restore_seen(path, &confirmed.rev)?;
        check_same_restore_plan(&seen.plan, confirmed)?;
        let plan = &seen.plan;
        let config = seen.config;
        let index_mode = seen.index.map(|e| e.0);
        let saved = match (&seen.disk, plan.local.needs_backup()) {
            (Some(disk), true) => Some(self.restore_backup(plan, disk)?),
            _ => None,
        };
        let backup = saved.as_ref().map(|(name, _)| name.clone());
        let with_backup = |err: EngineError| match &backup {
            None => err,
            Some(backup) => EngineError::GitWithReason {
                command: "file.restore".to_owned(),
                reason: msg!(
                    "engine-note-semicolon",
                    text = err.to_string(),
                    note = msg!("engine-file-restore-backup-saved", backup = backup)
                ),
            },
        };
        let moved = || EngineError::NotAllowed(msg!("engine-file-restore-moved", path = path));

        // What is on disk is still what was saved (or still clean, or still absent). Checked
        // before the write and again once the temporary file is written, just before the
        // rename: a filter can take minutes, and an editor saving the file meanwhile would
        // otherwise lose that save, which is in no backup.
        let unchanged = || -> Result<bool, EngineError> {
            self.check_real_dirs(std::slice::from_ref(path))?;
            let now = self.disk_entry(path, index_mode, config)?;
            if now != seen.disk {
                return Ok(false);
            }
            Ok(match (&saved, &now, &seen.index) {
                (Some((_, blob)), Some(Disk::File { .. }), _) => {
                    self.hash_file(path, false)? == *blob
                }
                (Some(_), _, _) => true,
                (None, Some(disk), Some(entry)) => {
                    self.is_checkout_of(path, entry, disk, config)?
                }
                (None, _, _) => true,
            })
        };
        if !unchanged().map_err(with_backup)? {
            return Err(with_backup(moved()));
        }
        let (temp, written) = self.write_restored(plan, config).map_err(with_backup)?;
        let last = unchanged().and_then(|same| if same { Ok(()) } else { Err(moved()) });
        let renamed = last.and_then(|()| {
            // `rename` replaces the file or link (on Windows too, `MoveFileEx` with replace).
            std::fs::rename(&temp, self.worktree_path(path)).map_err(|e| {
                EngineError::NotAllowed(msg!(
                    "engine-file-restore-write-failed",
                    path = path,
                    error = e
                ))
            })
        });
        if let Err(err) = renamed {
            let _ = std::fs::remove_file(&temp);
            return Err(with_backup(err));
        }

        let mut warnings = Vec::new();
        let after = self
            .disk_entry(path, Some(plan.mode), config)
            .ok()
            .flatten();
        if after != Some(written) {
            warnings.push(self.restore_note(
                msg!("engine-file-restore-not-as-expected", path = path),
                backup.as_deref(),
            ));
        }
        let index_now = self
            .index_listing()
            .ok()
            .map(|l| l.get(path).map(|e| (e.mode, e.oid)));
        if index_now != Some(seen.index) {
            warnings.push(msg!("engine-file-restore-index-moved", path = path));
        }
        Ok(FileRestoreOutcome {
            plan: seen.plan,
            backup,
            warnings,
        })
    }

    /// Step 5: writes the file of `plan` to a temporary file next to it (removed on error);
    /// the temporary file and what will be on disk once it is renamed, as
    /// [`CliBackend::disk_entry`] reads it.
    fn write_restored(
        &self,
        plan: &FileRestorePlan,
        config: CheckoutConfig,
    ) -> Result<(PathBuf, Disk), EngineError> {
        let path = &plan.path;
        let full = self.worktree_path(path);
        let failed = |e: std::io::Error| {
            EngineError::NotAllowed(msg!(
                "engine-file-restore-write-failed",
                path = path,
                error = e
            ))
        };
        self.create_real_parents(path).map_err(failed)?;
        let temp = super::atomic::temp_name(&full);
        let result = (|| -> Result<Disk, EngineError> {
            let disk = if plan.mode == LINK {
                let target = self.blob(&plan.oid)?;
                if config.symlinks {
                    super::clean::make_link(&target, &temp).map_err(failed)?;
                    Disk::Link(target)
                } else {
                    let size = target.len() as u64;
                    let mut file = new_file(&temp, false).map_err(failed)?;
                    std::io::Write::write_all(&mut file, &target).map_err(failed)?;
                    file.sync_all().map_err(failed)?;
                    Disk::File { mode: LINK, size }
                }
            } else {
                let mut file = new_file(&temp, plan.mode == EXECUTABLE).map_err(failed)?;
                let mut size = 0u64;
                let args = Self::filters_args(path, &plan.oid);
                let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
                self.git
                    .stream_stdout(Some(&self.workdir), &args, |chunk| {
                        std::io::Write::write_all(&mut file, chunk)?;
                        size += chunk.len() as u64;
                        Ok(true)
                    })?;
                file.sync_all().map_err(failed)?;
                Disk::File {
                    mode: plan.mode,
                    size,
                }
            };
            Ok(disk)
        })();
        match result {
            Ok(disk) => Ok((temp, disk)),
            Err(err) => {
                let _ = std::fs::remove_file(&temp);
                Err(err)
            }
        }
    }

    /// The exact bytes and mode of what is at the path in a commit held by a new
    /// `refs/project/backup/discard-...` ref, verified: the ref and the blob saved.
    fn restore_backup(
        &self,
        plan: &FileRestorePlan,
        disk: &Disk,
    ) -> Result<(String, Oid), EngineError> {
        let path = &plan.path;
        let (mode, blob) = match disk {
            Disk::Link(target) => (LINK, self.hash_blob(target)?),
            Disk::File { mode, .. } => (*mode, self.hash_file(path, true)?),
        };
        let message = format!(
            "{BACKUP_MESSAGE}\n\nThe exact bytes and mode of the file before file.restore from \
             {} (`git show <commit>:<path>`):\n\n{path}\n",
            plan.rev
        );
        let commit = self.files_commit(&[(path.clone(), mode, blob)], &message, None)?;
        let backup = self.create_backup_ref("discard", &commit.to_string(), BACKUP_MESSAGE)?;
        let saved = self.ls_tree(&commit, std::slice::from_ref(path))?;
        if saved.get(path) != Some(&(mode, blob)) {
            return Err(EngineError::NotAllowed(msg!(
                "engine-file-restore-backup-incomplete",
                backup = backup,
                path = path
            )));
        }
        Ok((backup, blob))
    }

    /// `note` and, if there is one, where the file before the restore is.
    fn restore_note(&self, note: Message, backup: Option<&str>) -> Message {
        match backup {
            None => note,
            Some(backup) => msg!(
                "engine-note-semicolon",
                text = note,
                note = msg!("engine-file-restore-backup-saved", backup = backup)
            ),
        }
    }
}

const REGULAR: u32 = 0o100644;
const EXECUTABLE: u32 = 0o100755;

/// The path joined to the worktree stays inside it: every component is a normal name (no
/// root, Windows drive prefix, `.` or `..`), as the platform reads it. Checked before anything
/// is read or written at the path, after [`check_restore_path`].
fn check_inside_workdir(path: &RepoPath) -> Result<(), EngineError> {
    let relative = os_from_bytes(path.as_bytes());
    let relative = std::path::Path::new(&relative);
    let mut components = relative.components().peekable();
    let normal = components.peek().is_some()
        && components.all(|c| matches!(c, std::path::Component::Normal(_)));
    if normal {
        return Ok(());
    }
    Err(EngineError::InvalidParams {
        id: "file.restore",
        reason: msg!("engine-file-restore-bad-name", path = path),
    })
}

fn unreadable(path: &RepoPath, e: std::io::Error) -> EngineError {
    EngineError::NotAllowed(msg!(
        "engine-file-restore-unreadable",
        path = path,
        error = e
    ))
}

/// A new file (`create_new`) with the permissions git gives a checked-out file: `0777` for an
/// executable, `0666` otherwise, minus the umask.
fn new_file(path: &std::path::Path, executable: bool) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if executable { 0o777 } else { 0o666 });
    }
    #[cfg(not(unix))]
    let _ = executable;
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defense in depth after `check_path` and `check_restore_path`: only normal components.
    #[test]
    fn joined_paths_stay_inside_the_worktree() {
        for bad in ["", "/etc/passwd", "a/../../x", "..", "./x"] {
            assert!(check_inside_workdir(&bad.into()).is_err(), "{bad}");
        }
        for good in ["a", "a/b.txt", ".gitignore", "a:b"] {
            assert_eq!(
                check_inside_workdir(&good.into()).is_ok(),
                !(cfg!(windows) && good.contains(':')),
                "{good}"
            );
        }
        if cfg!(windows) {
            for bad in ["C:\\x", "C:x", "\\\\server\\share\\x", "a\\..\\..\\x"] {
                assert!(check_inside_workdir(&bad.into()).is_err(), "{bad}");
            }
        }
    }
}
