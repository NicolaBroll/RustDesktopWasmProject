use super::*;
use crate::diff;

pub(super) fn signer(sig: &Signature) -> String {
    format!("{} <{}>", sig.name, sig.email)
}

/// What the file part of the details panel needs besides the commit.
#[derive(Clone, Copy)]
pub(crate) struct FilesUi<'a> {
    /// The file of the open diff, highlighted.
    pub open: Option<&'a DiffTarget>,
    /// The tree browsed (S69): shown in place of the changed files when it is of this commit.
    pub tree: &'a crate::tree::TreeBox,
    /// No write in progress and no dialog open: "Restore…" can start.
    pub can_write: bool,
}

/// Panel on the right: message and metadata of the selected commit, then the changed files, or
/// all the files of the commit when they are browsed (S69).
///
/// `selected` is the commit of the list: while `commit.show` works its message
/// and metadata are shown right away, the files arrive later.
pub(crate) fn details_panel(
    ui: &mut Ui,
    selected: Option<&Commit>,
    shown: Shown<'_>,
    files_ui: FilesUi<'_>,
    actions: &mut Vec<Action>,
) {
    let FilesUi {
        open,
        tree,
        can_write,
    } = files_ui;
    let (commit, compared_to) = match &shown {
        Shown::Nothing => {
            ui.centered_and_justified(|ui| ui.weak(tr!("details-no-commit")));
            return;
        }
        Shown::Loaded(details) => (Some(&details.commit), Some(details.compared_to)),
        Shown::Loading(id) | Shown::Failed(id, _) => (selected.filter(|c| c.id == *id), None),
    };
    // The message can be long: it scrolls on its own and leaves the files their rows, at least
    // half the panel when they are many.
    let files = match &shown {
        Shown::Loaded(details) => match tree.browse_of(details.commit.id) {
            // The tree's rows, folders opened included.
            Some(browse) => browse.rows().len().max(1),
            None => details.files.len().max(1),
        },
        _ => 1,
    };
    let files_h = FILES_TITLE + files as f32 * (FILE_ROW_HEIGHT + ui.spacing().item_spacing.y);
    let max_header = (ui.available_height() - files_h.min(ui.available_height() * 0.5)).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt("details-head")
        .max_height(max_header)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if let Some(commit) = commit {
                commit_header(ui, commit, compared_to, actions);
            }
        });
    ui.separator();
    match shown {
        Shown::Nothing => {}
        Shown::Loading(_) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("details-loading-files"));
            });
        }
        Shown::Failed(_, error) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            if ui.button(tr!("details-retry")).clicked() {
                actions.push(Action::RetryDetails);
            }
        }
        Shown::Loaded(details) => {
            let id = details.commit.id;
            let browse = tree.browse_of(id);
            files_switch(ui, id, browse.is_some(), actions);
            match browse {
                Some(browse) => {
                    let open_file = tree.file().filter(|f| f.rev == id).map(|f| &f.path);
                    tree_panel(ui, browse, open_file, can_write, actions);
                }
                None => changed_files(
                    ui,
                    DiffSource::Commit(id),
                    id,
                    &details.files,
                    open,
                    Some(RestoreFrom {
                        parent: details.compared_to,
                        can_write,
                    }),
                    actions,
                ),
            }
        }
    }
}

/// Subject, body and metadata. `compared_to` is `None` until `commit.show` answers.
pub(super) fn commit_header(
    ui: &mut Ui,
    commit: &Commit,
    compared_to: Option<Option<Oid>>,
    actions: &mut Vec<Action>,
) {
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(&commit.summary).heading()).wrap());
    if !commit.body.is_empty() {
        ui.add_space(4.0);
        ui.add(egui::Label::new(&commit.body).wrap());
    }
    ui.add_space(8.0);
    egui::Grid::new("details-commit")
        .num_columns(2)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            ui.weak(tr!("details-commit"));
            oid_copy(ui, commit.id);
            ui.end_row();

            ui.weak(if commit.parents.len() == 1 {
                tr!("details-parent")
            } else {
                tr!("details-parents")
            });
            ui.horizontal_wrapped(|ui| {
                if commit.parents.is_empty() {
                    ui.weak(tr!("details-no-parents"));
                }
                for parent in &commit.parents {
                    oid_link(ui, *parent, actions);
                }
            });
            ui.end_row();

            for (title, sig) in [
                (tr!("details-author"), &commit.author),
                (tr!("details-committer"), &commit.committer),
            ] {
                ui.weak(title);
                ui.vertical(|ui| {
                    // One line, cut with "…" in a narrow panel: the whole text on hover.
                    ui.add(egui::Label::new(signer(sig)).truncate());
                    ui.weak(date_time_zone(sig));
                });
                ui.end_row();
            }

            ui.weak(tr!("details-compared-to"));
            match compared_to {
                None => {
                    ui.weak("…");
                }
                Some(None) => {
                    ui.label(tr!("details-root-commit"));
                }
                Some(Some(base)) => {
                    ui.horizontal_wrapped(|ui| {
                        oid_link(ui, base, actions);
                        if commit.is_merge() {
                            ui.weak(tr!("details-first-parent"));
                        }
                    });
                }
            }
            ui.end_row();
        });
    if commit.is_merge() {
        ui.add_space(4.0);
        ui.colored_label(
            theme::merge(ui.visuals().dark_mode),
            tr!("details-merge-commit"),
        );
    }
    ui.add_space(4.0);
}

/// "Restore…" in the menu of the changed files of a commit (S69).
#[derive(Clone, Copy)]
pub(super) struct RestoreFrom {
    /// The commit the files are compared to (the first parent): "the version before".
    pub parent: Option<Oid>,
    /// No write in progress and no dialog open.
    pub can_write: bool,
}

/// Height of the files' title and the separator above it.
const FILES_TITLE: f32 = 56.0;

/// "Changed files" | "All files" above the file list of a commit (S69).
fn files_switch(ui: &mut Ui, id: Oid, browsing: bool, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let changes = ui
            .selectable_label(!browsing, tr!("tree-tab-changes"))
            .on_hover_text(tr!("tree-tab-changes-hint"));
        if changes.clicked() && browsing {
            actions.push(Action::Tree(crate::tree::Action::Changes));
        }
        let all = ui
            .selectable_label(browsing, tr!("tree-tab-all"))
            .on_hover_text(tr!("tree-tab-all-hint", id = id.short()));
        if all.clicked() && !browsing {
            actions.push(Action::Tree(crate::tree::Action::Browse(id)));
        }
    });
    ui.add_space(2.0);
}

/// Height of a row of the file list.
pub(super) const FILE_ROW_HEIGHT: f32 = 20.0;

fn reveal_file_id() -> egui::Id {
    egui::Id::unique("reveal-open-file")
}

/// Called by the tab every frame, before its panels are drawn: the file lists bring the row of
/// the open file into view (it was chosen with the keyboard, [`crate::file_nav`]).
pub(crate) fn set_reveal_file(ctx: &egui::Context, reveal: bool) {
    ctx.data_mut(|d| d.insert_temp(reveal_file_id(), reveal));
}

/// Inside `ScrollArea::show_rows` of a file list, before the rows from `first` on are drawn:
/// when the open file was chosen with the keyboard, scrolls the list as little as needed to show
/// its row `open`, drawn or not.
pub(super) fn reveal_open_row(ui: &Ui, first: usize, open: Option<usize>, row_height: f32) {
    let Some(open) = open else {
        return;
    };
    if !ui
        .ctx()
        .data(|d| d.get_temp(reveal_file_id()).unwrap_or(false))
    {
        return;
    }
    let step = row_height + ui.spacing().item_spacing.y;
    let top = ui.cursor().top() + (open as f32 - first as f32) * step;
    let rect = egui::Rect::from_min_size(
        egui::pos2(ui.cursor().left(), top),
        vec2(ui.available_width(), row_height),
    );
    ui.scroll_to_rect(rect, None);
}

/// List of the changed files of `source` (a commit or a comparison), virtualized: only the
/// visible rows are drawn. A click on a file opens its diff; the file of the open diff (`open`)
/// is highlighted. Blame and history in the menu are at commit `commit`; with `restore` (the
/// files of a commit, not of a comparison) the menu also restores a version (S69).
pub(super) fn changed_files(
    ui: &mut Ui,
    source: DiffSource,
    commit: Oid,
    files: &[ChangedFile],
    open: Option<&DiffTarget>,
    restore: Option<RestoreFrom>,
    actions: &mut Vec<Action>,
) {
    ui.strong(tr!("details-files-changed", n = files.len()));
    ui.add_space(2.0);
    let font = theme::body();
    let mono = theme::mono();
    let text = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    egui::ScrollArea::vertical()
        .id_salt("details-file")
        .auto_shrink(false)
        .show_rows(ui, FILE_ROW_HEIGHT, files.len(), |ui, range| {
            let open_row = open
                .filter(|t| t.source == source)
                .and_then(|t| files.iter().position(|f| f.path == t.path));
            reveal_open_row(ui, range.start, open_row, FILE_ROW_HEIGHT);
            for file in &files[range] {
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), FILE_ROW_HEIGHT),
                    Sense::click(),
                );
                let target = DiffTarget {
                    source,
                    path: file.path.clone(),
                };
                if open == Some(&target) {
                    ui.painter()
                        .rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
                } else if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
                }
                theme::focus_ring(ui, &response, rect);
                let painter = ui.painter_at(rect);
                let color = theme::change(file.change);
                let badge = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 11.0, rect.center().y),
                    vec2(18.0, 16.0),
                );
                painter.rect_filled(badge, 3.0, color);
                painter.text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    change_letter(file.change),
                    mono.clone(),
                    theme::ON_BADGE,
                );

                // On the right: similarity and submodule marker.
                let mut right = rect.right() - 4.0;
                let mut tail = file_score(file);
                if file.is_submodule() {
                    tail = tr!("details-submodule-tail", tail = tail)
                        .trim_start()
                        .to_owned();
                }
                if !tail.is_empty() {
                    let galley = painter.layout_no_wrap(tail, font.clone(), weak);
                    right -= galley.size().x;
                    let top = rect.center().y - galley.size().y / 2.0;
                    painter.galley(egui::pos2(right, top), galley, weak);
                    right -= 8.0;
                }

                let left = badge.right() + 6.0;
                let galley = painter.layout_job(path_job(file, &font, text, weak, right - left));
                let top = rect.center().y - galley.size().y / 2.0;
                painter.galley(egui::pos2(left, top), galley, text);

                let response = response.on_hover_text(file_tooltip(file));
                if response.clicked() {
                    actions.push(Action::Diff(diff::Action::Open(target.clone())));
                }
                response.context_menu(|ui| {
                    if ui.button(tr!("details-show-diff")).clicked() {
                        actions.push(Action::Diff(diff::Action::Open(target)));
                        ui.close();
                    }
                    ui.separator();
                    let blame_off = (file.change == Change::Deleted)
                        .then(|| tr!("details-blame-deleted"))
                        .or_else(|| file.is_submodule().then(|| tr!("details-blame-submodule")));
                    file_menu_entries(ui, &file.path, Some(commit), blame_off, actions);
                    if let Some(from) = restore {
                        ui.separator();
                        let [this, before] = crate::restore::of_changed(commit, from.parent, file);
                        restore_entries(ui, this, before, from.can_write, actions);
                        ui.separator();
                    }
                    launch_entries(ui, &file.path, file.change == Change::Deleted, actions);
                });
            }
        });
}

pub(super) fn file_tooltip(file: &ChangedFile) -> String {
    let mut lines = vec![format!(
        "{} ({})",
        file_path(file),
        format::change_name(file.change)
    )];
    if let Some(score) = file.score {
        lines.push(tr!("details-similarity", score = score));
    }
    if file.old_mode != file.new_mode && file.old_mode != 0 && file.new_mode != 0 {
        lines.push(tr!(
            "details-mode",
            old = format!("{:o}", file.old_mode),
            new = format!("{:o}", file.new_mode)
        ));
    }
    if file.is_submodule() {
        lines.push(tr!("details-submodule"));
    }
    lines.push(tr!("details-click-diff"));
    lines.join("\n")
}
