//! The backups (S68), in place of the graph: the list in the center, the selected one on the
//! right as a commit, the apply and delete dialogs. State in [`crate::backup`].

use super::*;
use crate::backup::{self, BackupBox, Dialog, Phase, Target};
use crate::settings::DateFormat;
use egui::{Rect, pos2};
use project_engine::BackupInfo;

/// Height of a row: two lines.
const ROW_HEIGHT: f32 = 40.0;
const PAD: f32 = 6.0;

/// The center while the backups are shown: "Close", the title and the count, "Refresh" and
/// "Delete those older than 30 days…", then the list (newest first).
pub(crate) fn backups_view(
    ui: &mut Ui,
    repo: &RepoView,
    can_write: bool,
    dates: DateFormat,
    actions: &mut Vec<Action>,
) {
    let backups = &repo.backups;
    let now = commits::unix_now();
    toolbar(ui, backups, can_write, now, actions);
    ui.add(egui::Label::new(RichText::new(tr!("backup-intro")).weak()).wrap());
    ui.separator();
    if let Some(error) = backups.list_error() {
        ui.add(
            egui::Label::new(
                RichText::new(tr!("backup-list-error", error = error))
                    .color(ui.visuals().error_fg_color),
            )
            .wrap(),
        );
    }
    let Some(list) = backups.list() else {
        if backups.list_error().is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("backup-loading"));
            });
        }
        return;
    };
    if list.is_empty() {
        ui.centered_and_justified(|ui| ui.weak(tr!("backup-none")));
        return;
    }
    let now = match dates {
        DateFormat::Relative => Some(now),
        DateFormat::Absolute => None,
    };
    egui::ScrollArea::vertical()
        .id_salt("backup-list")
        .auto_shrink(false)
        .show_rows(ui, ROW_HEIGHT, list.len(), |ui, range| {
            for info in &list[range] {
                row(ui, info, backups.is_selected(&info.name), now, actions);
            }
        });
}

fn toolbar(ui: &mut Ui, backups: &BackupBox, can_write: bool, now: i64, actions: &mut Vec<Action>) {
    // Wrapped: in a narrow window the buttons go to a second line instead of over the title.
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr!("backup-close"))
            .on_hover_text(tr!("backup-close-hint"))
            .clicked()
        {
            actions.push(Action::Backup(backup::Action::Close));
        }
        ui.separator();
        ui.strong(tr!("backup-title"));
        if let Some(list) = backups.list() {
            ui.weak(tr!("backup-count", n = list.len()));
        }
        ui.separator();
        let refresh = ui
            .add_enabled(!backups.loading(), egui::Button::new(tr!("backup-refresh")))
            .on_hover_text(tr!("backup-refresh-hint"));
        if refresh.clicked() {
            actions.push(Action::Backup(backup::Action::Refresh));
        }
        let (old, kept) = backups.old(now);
        let label = tr!("backup-delete-old", days = backup::OLD_DAYS, n = old);
        let hint = if kept > 0 {
            tr!(
                "backup-delete-old-hint-kept",
                days = backup::OLD_DAYS,
                kept = kept
            )
        } else {
            tr!("backup-delete-old-hint", days = backup::OLD_DAYS)
        };
        let disabled = if can_write {
            tr!("backup-delete-old-none", days = backup::OLD_DAYS)
        } else {
            wait()
        };
        if ui
            .add_enabled(can_write && old > 0, egui::Button::new(label))
            .on_hover_text(hint)
            .on_disabled_hover_text(disabled)
            .clicked()
        {
            actions.push(Action::Backup(backup::Action::DeleteOld));
        }
    });
}

/// A row: the kind on a badge and the subject; below, the date, the short id and the two
/// marks ("on a branch", "undo can use it"). A click selects it, Ctrl/Cmd+click adds it.
fn row(
    ui: &mut Ui,
    info: &BackupInfo,
    selected: bool,
    now: Option<i64>,
    actions: &mut Vec<Action>,
) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let (text, weak) = if selected {
        ui.painter()
            .rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
        theme::on_selection(ui.visuals())
    } else {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        (ui.visuals().text_color(), ui.visuals().weak_text_color())
    };
    theme::focus_ring(ui, &response, rect);
    let painter = ui.painter_at(rect);
    let font = theme::body();
    let small = theme::small();
    let top = rect.top() + 11.0;
    // The kind on a badge.
    let kind = painter.layout_no_wrap(backup::kind_label(info), small.clone(), theme::ON_BADGE);
    let badge = Rect::from_min_size(
        pos2(rect.left() + PAD, top - 8.0),
        vec2(kind.size().x + 8.0, 16.0),
    );
    painter.rect_filled(badge, 3.0, kind_colour(info));
    painter.galley(
        pos2(badge.left() + 4.0, badge.center().y - kind.size().y / 2.0),
        kind,
        theme::ON_BADGE,
    );
    // The subject, cut at the edge.
    let left = badge.right() + PAD;
    let width = (rect.right() - left - PAD).max(10.0);
    let (subject, colour) = if info.subject.is_empty() {
        (tr!("backup-no-subject"), weak)
    } else {
        (info.subject.clone(), text)
    };
    let subject = one_line(&painter, subject, font, colour, width);
    painter.galley(pos2(left, top - subject.size().y / 2.0), subject, colour);
    // Date, id and marks.
    let mut parts = vec![backup::list_date(info, now), info.id.short()];
    if info.held_elsewhere {
        parts.push(tr!("backup-badge-held"));
    }
    if info.in_journal {
        parts.push(tr!("backup-badge-journal"));
    }
    if info.in_operation {
        parts.push(tr!("backup-badge-operation"));
    }
    if info.stash_like {
        parts.push(tr!("backup-badge-stash-like"));
    }
    let width = (rect.right() - rect.left() - 2.0 * PAD).max(10.0);
    let second = one_line(&painter, parts.join("  ·  "), small, weak, width);
    let y = rect.bottom() - 11.0 - second.size().y / 2.0;
    painter.galley(pos2(rect.left() + PAD, y), second, weak);
    let response = response.on_hover_text(backup::tooltip(info));
    if response.clicked() {
        let add = ui.input(|i| i.modifiers.command);
        actions.push(Action::Backup(backup::Action::Select {
            name: info.name.clone(),
            add,
        }));
    }
}

/// `text` on one line at most `width` wide, cut with "…".
pub(super) fn one_line(
    painter: &egui::Painter,
    text: String,
    font: FontId,
    colour: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// The colour of a kind's badge: what can be applied (stash-like) and what holds commits of a
/// branch apart.
fn kind_colour(info: &BackupInfo) -> Color32 {
    if info.stash_like {
        theme::change(Change::Modified)
    } else if info.held_elsewhere {
        theme::change(Change::Added)
    } else {
        theme::change(Change::Renamed)
    }
}

/// The right panel while the backups are shown: the selected backup (what saved it, when,
/// whether it is on a branch or needed by undo), its actions, then the commit it is: message,
/// metadata and files (a click opens the diff in the center).
pub(crate) fn backup_panel(ui: &mut Ui, repo: &RepoView, writing: bool, actions: &mut Vec<Action>) {
    let backups = &repo.backups;
    let can_write = !writing && !repo.modal_open();
    let Some(info) = backups.shown() else {
        ui.centered_and_justified(|ui| ui.weak(tr!("backup-pick")));
        return;
    };
    let count = backups.selection().len();
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(backup::kind_label(info)).heading()).wrap());
    ui.add(egui::Label::new(RichText::new(backup::kind_hint(info)).weak()).wrap());
    ui.add_space(6.0);
    egui::Grid::new("backup-details")
        .num_columns(2)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            ui.weak(tr!("backup-field-ref"));
            ui.add(egui::Label::new(RichText::new(&info.name).monospace()).truncate())
                .on_hover_text(&info.name);
            ui.end_row();
            ui.weak(tr!("backup-field-id"));
            oid_copy(ui, info.id);
            ui.end_row();
            ui.weak(tr!("backup-field-saved"));
            ui.label(backup::date(info));
            ui.end_row();
        });
    ui.add_space(4.0);
    let held = if info.held_elsewhere {
        tr!("backup-held-elsewhere")
    } else {
        tr!("backup-only-here")
    };
    ui.add(egui::Label::new(held).wrap())
        .on_hover_text(if info.held_elsewhere {
            tr!("backup-held-elsewhere-hint")
        } else {
            tr!("backup-only-here-hint")
        });
    if info.in_journal {
        ui.add(
            egui::Label::new(
                RichText::new(tr!("backup-in-journal")).color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        )
        .on_hover_text(tr!("backup-in-journal-hint"));
    }
    if info.in_operation {
        ui.add(
            egui::Label::new(
                RichText::new(tr!("backup-in-operation")).color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        )
        .on_hover_text(tr!("backup-in-operation-hint"));
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| panel_actions(ui, backups, info, count, can_write, actions));
    ui.separator();
    match repo.details.shown() {
        Shown::Nothing => {}
        Shown::Loading(_) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("backup-commit-loading"));
            });
        }
        Shown::Failed(_, error) => {
            ui.add(
                egui::Label::new(
                    RichText::new(tr!("backup-commit-error", error = error))
                        .color(ui.visuals().error_fg_color),
                )
                .wrap(),
            );
            if ui.button(tr!("backup-retry")).clicked() {
                actions.push(Action::RetryDetails);
            }
        }
        Shown::Loaded(details) => {
            let id = details.commit.id;
            egui::ScrollArea::vertical()
                .id_salt("backup-commit")
                .max_height((ui.available_height() * 0.45).max(80.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    commit_header(ui, &details.commit, Some(details.compared_to), actions);
                });
            ui.separator();
            changed_files(
                ui,
                DiffSource::Commit(id),
                id,
                &details.files,
                repo.diff.target(),
                Some(RestoreFrom {
                    parent: details.compared_to,
                    can_write,
                }),
                actions,
            );
        }
    }
}

/// "Create a branch here…", "Apply to the working tree…" (stash-like backups only) and
/// "Delete…" (every selected backup).
fn panel_actions(
    ui: &mut Ui,
    backups: &BackupBox,
    info: &BackupInfo,
    count: usize,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    let button = ui
        .add_enabled(can_write, egui::Button::new(tr!("backup-new-branch")))
        .on_hover_text(tr!("backup-new-branch-hint", id = info.id.short()))
        .on_disabled_hover_text(wait());
    if button.clicked() {
        actions.push(Action::Backup(backup::Action::NewBranch));
    }
    if info.stash_like {
        let button = ui
            .add_enabled(can_write, egui::Button::new(tr!("backup-apply")))
            .on_hover_text(tr!("backup-apply-hint"))
            .on_disabled_hover_text(wait());
        if button.clicked() {
            actions.push(Action::Backup(backup::Action::Apply));
        }
    }
    let blocked = backups.delete_blocked();
    let label = if count > 1 {
        tr!("backup-delete-selected", n = count)
    } else {
        tr!("backup-delete")
    };
    let button = ui
        .add_enabled(
            can_write && blocked.is_none(),
            egui::Button::new(RichText::new(label).color(ui.visuals().error_fg_color)),
        )
        .on_hover_text(tr!("backup-delete-hint"))
        .on_disabled_hover_text(blocked.unwrap_or_else(wait));
    if button.clicked() {
        actions.push(Action::Backup(backup::Action::Delete));
    }
}

/// The open dialog of the backups view: "Apply to the working tree?", the red confirmation of
/// a deletion with the engine's text, or the refusal.
pub(crate) fn backup_dialog(
    ctx: &egui::Context,
    repo: &RepoView,
    dialog: &Dialog,
    actions: &mut Vec<Action>,
) {
    let modal = egui::Modal::new(egui::Id::unique("backup-dialog")).show(ctx, |ui| {
        ui.set_max_width(500.0);
        match dialog {
            Dialog::Apply(info) => apply_dialog(ui, repo, info, actions),
            Dialog::Delete {
                target,
                phase: Phase::Confirm(reason),
            } => delete_dialog(ui, target, reason, actions),
            Dialog::Delete {
                phase: Phase::Refused(message),
                ..
            } => refused_dialog(ui, message, actions),
            Dialog::Delete { .. } => {}
        }
    });
    if modal.should_close() {
        actions.push(Action::Backup(backup::Action::CloseDialog));
    }
}

/// "Apply this backup to the working tree?": what happens, "Also restore the staged changes",
/// "Apply" (also Ctrl+Enter) and "Cancel".
fn apply_dialog(ui: &mut Ui, repo: &RepoView, info: &BackupInfo, actions: &mut Vec<Action>) {
    ui.heading(tr!("backup-apply-title"));
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(tr!(
            "backup-apply-body",
            kind = backup::kind_label(info),
            date = backup::date(info),
            id = info.id.short()
        ))
        .wrap(),
    );
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(tr!("backup-apply-note")).weak()).wrap());
    ui.add_space(6.0);
    let mut restore = repo.stash.restore_index;
    if ui
        .checkbox(&mut restore, tr!("backup-apply-restore-index"))
        .on_hover_text(tr!("backup-apply-restore-index-hint"))
        .changed()
    {
        actions.push(Action::Stash(crate::stash::Action::RestoreIndex(restore)));
    }
    ui.add_space(10.0);
    let confirm = crate::keys::confirm(ui.ctx());
    ui.horizontal(|ui| {
        if ui.button(tr!("backup-apply-button")).clicked() || confirm {
            actions.push(Action::Backup(backup::Action::ConfirmApply));
        }
        if ui.add(cancel_button()).clicked() {
            actions.push(Action::Backup(backup::Action::CloseDialog));
        }
    });
}

/// The red confirmation of a deletion: what goes for good (the engine's text: how many, which,
/// how many hold commits found nowhere else, how many are kept). "Cancel" has the focus and
/// Enter never deletes: only a click (or Space on the focused button) does.
fn delete_dialog(ui: &mut Ui, target: &Target, reason: &str, actions: &mut Vec<Action>) {
    let title = match target {
        Target::Refs(refs) => tr!("backup-delete-title", n = refs.len()),
        Target::Old(_) => tr!("backup-delete-old-title", days = backup::OLD_DAYS),
    };
    ui.heading(RichText::new(title).color(ui.visuals().error_fg_color));
    ui.add_space(6.0);
    ui.strong(tr!("backup-delete-what-happens"));
    egui::ScrollArea::vertical()
        .id_salt("backup-delete-reason")
        .max_height(220.0)
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(reason).monospace()).wrap());
        });
    ui.add_space(6.0);
    ui.add(egui::Label::new(tr!("backup-delete-forever")).wrap());
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let button = danger_button(ui, tr!("backup-delete-confirm"));
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.add(button).clicked() && !enter {
            actions.push(Action::Backup(backup::Action::ConfirmDelete));
        }
        let cancel = ui.add(cancel_button());
        if ui.memory(|m| m.focused().is_none()) {
            cancel.request_focus();
        }
        if cancel.clicked() {
            actions.push(Action::Backup(backup::Action::CloseDialog));
        }
    });
}

/// A deletion refused or failed (a backup moved since it was listed, one the journal names):
/// the engine's text and "Close"; the list is being read again.
fn refused_dialog(ui: &mut Ui, message: &str, actions: &mut Vec<Action>) {
    ui.heading(tr!("backup-delete-refused-title"));
    ui.add_space(6.0);
    ui.add(egui::Label::new(RichText::new(message).color(ui.visuals().error_fg_color)).wrap());
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(tr!("backup-delete-refused-note")).weak()).wrap());
    ui.add_space(10.0);
    let close = ui.button(tr!("backup-dialog-close"));
    if ui.memory(|m| m.focused().is_none()) {
        close.request_focus();
    }
    if close.clicked() {
        actions.push(Action::Backup(backup::Action::CloseDialog));
    }
}
