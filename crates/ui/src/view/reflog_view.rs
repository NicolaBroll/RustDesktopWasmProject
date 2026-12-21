//! The reflog (S71), in place of the graph as the backups view: the entries in the center, the
//! selected one on the right as a commit with the ways to recover it. State in
//! [`crate::reflog`].

use super::backup_view::one_line;
use super::*;
use crate::reflog::{self, Group, ReflogBox};
use crate::settings::DateFormat;
use egui::{Rect, pos2};
use project_engine::ReflogEntry;

/// Height of a row: two lines.
const ROW_HEIGHT: f32 = 40.0;
const PAD: f32 = 6.0;

/// The center while the reflog is shown: "Close", the title and the count, "Refresh", then the
/// entries (newest first) and "Load more" at the end while there are older ones.
pub(crate) fn reflog_view(
    ui: &mut Ui,
    repo: &RepoView,
    dates: DateFormat,
    actions: &mut Vec<Action>,
) {
    let reflog = &repo.reflog;
    let name = reflog.title_name();
    toolbar(ui, reflog, &name, actions);
    ui.add(
        egui::Label::new(RichText::new(tr!("reflog-intro", name = name.as_str())).weak()).wrap(),
    );
    ui.separator();
    if let Some(error) = reflog.error() {
        ui.add(
            egui::Label::new(
                RichText::new(tr!("reflog-error", error = error))
                    .color(ui.visuals().error_fg_color),
            )
            .wrap(),
        );
    }
    let Some(entries) = reflog.entries() else {
        if reflog.error().is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("reflog-loading"));
            });
        }
        return;
    };
    if entries.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.weak(tr!("reflog-empty", name = name.as_str()));
            ui.add(egui::Label::new(RichText::new(tr!("reflog-empty-hint")).weak().small()).wrap());
        });
        return;
    }
    let now = match dates {
        DateFormat::Relative => Some(commits::unix_now()),
        DateFormat::Absolute => None,
    };
    let more = reflog.has_more();
    let rows = entries.len() + usize::from(more);
    egui::ScrollArea::vertical()
        .id_salt("reflog-list")
        .auto_shrink(false)
        .show_rows(ui, ROW_HEIGHT, rows, |ui, range| {
            for index in range {
                match entries.get(index) {
                    Some(entry) => row(ui, entry, index, reflog.is_selected(entry), now, actions),
                    None => more_row(ui, reflog, actions),
                }
            }
        });
}

fn toolbar(ui: &mut Ui, reflog: &ReflogBox, name: &str, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr!("reflog-close"))
            .on_hover_text(tr!("reflog-close-hint"))
            .clicked()
        {
            actions.push(Action::Reflog(reflog::Action::Close));
        }
        ui.separator();
        ui.strong(tr!("reflog-title", name = name));
        if let Some(entries) = reflog.entries() {
            ui.weak(if reflog.has_more() {
                tr!("reflog-count-more", n = entries.len())
            } else {
                tr!("reflog-count", n = entries.len())
            });
        }
        ui.separator();
        let refresh = ui
            .add_enabled(
                !reflog.loading() || reflog.loading_more(),
                egui::Button::new(tr!("reflog-refresh")),
            )
            .on_hover_text(tr!("reflog-refresh-hint"));
        if refresh.clicked() {
            actions.push(Action::Reflog(reflog::Action::Refresh));
        }
    });
}

/// The last row while older entries are left: "Load more", or a spinner while they are read.
fn more_row(ui: &mut Ui, reflog: &ReflogBox, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(PAD, 8.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if reflog.loading_more() {
        child.spinner();
        child.weak(tr!("reflog-more-loading"));
    } else if child
        .button(tr!("reflog-more"))
        .on_hover_text(tr!("reflog-more-hint", n = reflog::PAGE))
        .clicked()
    {
        actions.push(Action::Reflog(reflog::Action::More));
    }
}

/// A row: the action on a badge and the reflog message; below, the date, the short id, the
/// selector and, in the warning colour, "not on any branch" when no ref holds the commit.
fn row(
    ui: &mut Ui,
    entry: &ReflogEntry,
    index: usize,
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
    let small = theme::small();
    let top = rect.top() + 11.0;
    // The action on a badge.
    let label = painter.layout_no_wrap(
        reflog::action_label(entry.action),
        small.clone(),
        theme::ON_BADGE,
    );
    let badge = Rect::from_min_size(
        pos2(rect.left() + PAD, top - 8.0),
        vec2(label.size().x + 8.0, 16.0),
    );
    painter.rect_filled(badge, 3.0, action_colour(entry));
    painter.galley(
        pos2(badge.left() + 4.0, badge.center().y - label.size().y / 2.0),
        label,
        theme::ON_BADGE,
    );
    // The message, cut at the edge.
    let left = badge.right() + PAD;
    let width = (rect.right() - left - PAD).max(10.0);
    let message = one_line(&painter, entry.message.clone(), theme::body(), text, width);
    painter.galley(pos2(left, top - message.size().y / 2.0), message, text);
    // Date, id, selector; the mark last, in the warning colour.
    let y = rect.bottom() - 11.0;
    let mut right = rect.right() - PAD;
    if !entry.on_a_ref {
        let colour = if selected {
            text
        } else {
            ui.visuals().warn_fg_color
        };
        let mark = painter.layout_no_wrap(tr!("reflog-off-ref"), small.clone(), colour);
        right -= mark.size().x;
        painter.galley(pos2(right, y - mark.size().y / 2.0), mark, colour);
        right -= PAD;
    }
    let parts = [
        reflog::list_date(entry, now),
        entry.id.short(),
        entry.selector.clone(),
    ];
    let width = (right - rect.left() - PAD).max(10.0);
    let second = one_line(&painter, parts.join("  ·  "), small, weak, width);
    painter.galley(
        pos2(rect.left() + PAD, y - second.size().y / 2.0),
        second,
        weak,
    );
    let response = response.on_hover_text(reflog::tooltip(entry));
    if response.clicked() {
        actions.push(Action::Reflog(reflog::Action::Select(index)));
    }
}

/// The colour of an action's badge, by its group (the colours of the backup kinds).
fn action_colour(entry: &ReflogEntry) -> Color32 {
    match reflog::group(entry.action) {
        Group::Wrote => theme::change(Change::Added),
        Group::Moved => theme::change(Change::Modified),
        Group::Switched => theme::change(Change::Renamed),
        Group::Other => theme::change(Change::TypeChanged),
    }
}

/// The right panel while the reflog is shown: the selected entry (what moved the ref, when,
/// from where, whether a ref still holds the commit), its actions, then the commit: message,
/// metadata and files (a click opens the diff in the center).
pub(crate) fn reflog_panel(
    ui: &mut Ui,
    repo: &RepoView,
    writing: bool,
    ask_detach: bool,
    actions: &mut Vec<Action>,
) {
    let can_write = !writing && !repo.modal_open();
    let Some(entry) = repo.reflog.shown() else {
        ui.centered_and_justified(|ui| ui.weak(tr!("reflog-pick")));
        return;
    };
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(reflog::action_label(entry.action)).heading()).wrap());
    ui.add(egui::Label::new(RichText::new(&entry.message).weak()).wrap());
    ui.add_space(6.0);
    egui::Grid::new("reflog-details")
        .num_columns(2)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            ui.weak(tr!("reflog-field-selector"));
            ui.add(egui::Label::new(RichText::new(&entry.selector).monospace()).truncate())
                .on_hover_text(&entry.selector);
            ui.end_row();
            ui.weak(tr!("reflog-field-id"));
            oid_copy(ui, entry.id);
            ui.end_row();
            ui.weak(tr!("reflog-field-previous"));
            match entry.previous {
                Some(previous) => oid_copy(ui, previous),
                None => {
                    ui.weak(tr!("reflog-previous-none"));
                }
            }
            ui.end_row();
            ui.weak(tr!("reflog-field-date"));
            ui.label(reflog::date(entry));
            ui.end_row();
        });
    ui.add_space(4.0);
    if entry.on_a_ref {
        ui.add(egui::Label::new(tr!("reflog-on-ref")).wrap());
    } else {
        ui.add(
            egui::Label::new(
                RichText::new(tr!("reflog-off-ref-long")).color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        )
        .on_hover_text(tr!("reflog-off-ref-hint"));
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| panel_actions(ui, repo, entry, can_write, ask_detach, actions));
    ui.separator();
    match repo.details.shown() {
        Shown::Nothing => {}
        Shown::Loading(_) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("reflog-commit-loading"));
            });
        }
        Shown::Failed(_, error) => {
            ui.add(
                egui::Label::new(
                    RichText::new(tr!("reflog-commit-error", error = error))
                        .color(ui.visuals().error_fg_color),
                )
                .wrap(),
            );
            if ui.button(tr!("reflog-retry")).clicked() {
                actions.push(Action::RetryDetails);
            }
        }
        Shown::Loaded(details) => {
            let id = details.commit.id;
            egui::ScrollArea::vertical()
                .id_salt("reflog-commit")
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

/// "Create a branch here…", "Check out this commit…" (off when HEAD is detached there) and
/// "Reset «branch» to here…" (off on another branch's reflog, with the reason).
fn panel_actions(
    ui: &mut Ui,
    repo: &RepoView,
    entry: &ReflogEntry,
    can_write: bool,
    ask_detach: bool,
    actions: &mut Vec<Action>,
) {
    let id = entry.id;
    let button = ui
        .add_enabled(can_write, egui::Button::new(tr!("reflog-new-branch")))
        .on_hover_text(tr!("reflog-new-branch-hint", id = id.short()))
        .on_disabled_hover_text(wait());
    if button.clicked() {
        actions.push(Action::Reflog(reflog::Action::NewBranch));
    }
    let here = repo.head == Head::Detached(id);
    let button = ui
        .add_enabled(
            can_write && !here,
            egui::Button::new(tr!("commit-checkout")),
        )
        .on_hover_text(tr!("commit-checkout-hint", id = id.short()))
        .on_disabled_hover_text(if here {
            tr!("commit-checkout-here")
        } else {
            wait()
        });
    if button.clicked() {
        actions.push(Action::Branch(crate::branch::Action::CheckoutCommit {
            id,
            ask: ask_detach,
        }));
    }
    let in_operation = repo.status.as_ref().is_some_and(|s| s.operation.is_some());
    let (label, blocked) = reflog::reset_gate(repo.reflog.target(), &repo.head, in_operation);
    let button = ui
        .add_enabled(can_write && blocked.is_none(), egui::Button::new(label))
        .on_hover_text(tr!("reset-menu-hint", id = id.short()))
        .on_disabled_hover_text(blocked.unwrap_or_else(wait));
    if button.clicked() {
        actions.push(Action::Reset(crate::reset::Action::Open {
            target: id,
            what: crate::merge::commit_name(id, &repo.refs),
        }));
    }
}
