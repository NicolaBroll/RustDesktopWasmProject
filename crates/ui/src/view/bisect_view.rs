//! Drawing of the bisect (S70): the operation panel while a bisect is in progress and the
//! start dialog of the commit menu. The functions read the view and produce [`Action`]; they
//! change nothing directly.

use super::{cancel_button, default_enter, primary_button};
use crate::bisect::{self, Side, Stage, StartDialog};
use crate::{Action, RepoView};
use egui::{RichText, Ui};
use project_domain::{Oid, RefKind};
use project_engine::{BisectMark, BisectState};
use project_i18n::tr;

/// The panel under the bar during a bisect: what is left, the commit to test, "Good", "Bad",
/// "Skip" and "End bisect"; at the end the first bad commit (or the commits it can be) and
/// "End bisect" alone. `can_write`: no write or dialog in progress.
pub(crate) fn bisect_panel(
    ui: &mut Ui,
    repo: &RepoView,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    let state = repo.bisect.state();
    let warn = ui.visuals().warn_fg_color;
    egui::Frame::new()
        .fill(warn.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, warn.gamma_multiply(0.6)))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .outer_margin(egui::Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = RichText::new(tr!("bisect-title")).strong().color(warn);
                ui.add(egui::Label::new(title).truncate());
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| match state {
                        Some(state) => buttons(ui, state, can_write, actions),
                        None => {
                            ui.spinner();
                        }
                    },
                );
            });
            if let Some(state) = state {
                details(ui, repo, state, actions);
            }
            if let Some(error) = repo.bisect.error() {
                let text = RichText::new(tr!("bisect-read-error", error = error))
                    .color(ui.visuals().error_fg_color)
                    .small();
                ui.add(egui::Label::new(text).wrap());
            }
        });
}

/// From the right: "End bisect", then (until the end) "Skip", "Bad", "Good".
fn buttons(ui: &mut Ui, state: &BisectState, can_write: bool, actions: &mut Vec<Action>) {
    let ended = matches!(
        bisect::stage(state),
        Stage::Found(_) | Stage::OnlySkipped(_)
    );
    let end = tr!("bisect-end");
    let button = if ended {
        primary_button(ui, end, can_write)
    } else {
        egui::Button::new(end)
    };
    let response = ui
        .add_enabled(can_write, button)
        .on_hover_text(tr!("bisect-end-hint", start = bisect::start_name(state)))
        .on_disabled_hover_text(tr!("common-wait"));
    if response.clicked() {
        actions.push(Action::Bisect(bisect::Action::Reset));
    }
    if ended {
        return;
    }
    let id = state.current.short();
    for (mark, hint) in [
        (BisectMark::Skip, tr!("bisect-skip-hint", id = &id)),
        (
            BisectMark::Bad,
            tr!(
                "bisect-bad-hint",
                id = &id,
                term = bisect::mark_name(state, BisectMark::Bad)
            ),
        ),
        (
            BisectMark::Good,
            tr!(
                "bisect-good-hint",
                id = &id,
                term = bisect::mark_name(state, BisectMark::Good)
            ),
        ),
    ] {
        let text = RichText::new(bisect::button_text(state, mark));
        let text = if mark == BisectMark::Skip {
            text
        } else {
            text.strong()
        };
        let response = ui
            .add_enabled(can_write, egui::Button::new(text))
            .on_hover_text(hint)
            .on_disabled_hover_text(tr!("common-wait"));
        if response.clicked() {
            actions.push(Action::Bisect(bisect::Action::Mark { mark, rev: None }));
        }
    }
}

/// What is left, the commit to test or the first bad one (links that select it), and how the
/// bisect was started from the terminal.
fn details(ui: &mut Ui, repo: &RepoView, state: &BisectState, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(bisect::progress_text(state));
        match bisect::stage(state) {
            Stage::Found(id) => commit_link(ui, repo, id, actions),
            Stage::OnlySkipped(ids) => {
                for id in ids {
                    commit_link(ui, repo, id, actions);
                }
            }
            Stage::NeedBad | Stage::NeedGood | Stage::Testing { .. } => {
                ui.label(tr!("bisect-current-label"));
                commit_link(ui, repo, state.current, actions);
            }
        }
    });
    let counts = tr!(
        "bisect-counts",
        good = state.good.len(),
        skipped = state.skipped.len()
    );
    ui.weak(counts);
    for line in bisect::options_text(state) {
        ui.add(egui::Label::new(RichText::new(line).weak().small()).wrap());
    }
}

/// The short id and subject of `id` as a link that selects it in the graph.
fn commit_link(ui: &mut Ui, repo: &RepoView, id: Oid, actions: &mut Vec<Action>) {
    let subject = repo
        .list
        .commits()
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.summary.clone());
    let text = match &subject {
        Some(subject) => format!("{} {subject}", id.short()),
        None => id.short(),
    };
    let selected = repo.shown_commit() == Some(id);
    let response = ui
        .selectable_label(selected, RichText::new(text).monospace())
        .on_hover_text(tr!("bisect-select-hint", id = id.to_string()));
    if response.clicked() {
        actions.push(Action::SelectCommit(id));
    }
}

/// "Bisect: start here as bad…/good…": the other end, as a branch, tag or id (or chosen from
/// the refs), then "Start bisect".
pub(crate) fn bisect_dialog(
    ctx: &egui::Context,
    repo: &RepoView,
    dialog: &StartDialog,
    actions: &mut Vec<Action>,
) {
    let modal = egui::Modal::new(egui::Id::unique("bisect-dialog")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading(tr!("bisect-dialog-title"));
        ui.add_space(6.0);
        let (text, field, hint) = match dialog.side {
            Side::Bad => (
                tr!("bisect-dialog-bad-text", what = &dialog.what),
                tr!("bisect-dialog-good-field"),
                tr!("bisect-dialog-good-hint"),
            ),
            Side::Good => (
                tr!("bisect-dialog-good-text", what = &dialog.what),
                tr!("bisect-dialog-bad-field"),
                tr!("bisect-dialog-bad-hint"),
            ),
        };
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(6.0);
        ui.label(field);
        let enter = default_enter(ui);
        let id = ui.make_persistent_id("bisect-other");
        let mut other = dialog.other.clone();
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut other)
                .id(id)
                .hint_text(hint)
                .desired_width(300.0)
                .interactive(!dialog.sending);
            let response = ui.add(edit);
            if !dialog.sending && ui.memory(|m| m.focused().is_none()) {
                response.request_focus();
            }
            if response.changed() {
                actions.push(Action::Bisect(bisect::Action::Other(other.clone())));
            }
            ref_picker(ui, repo, dialog, actions);
        });
        ui.add(egui::Label::new(RichText::new(tr!("bisect-dialog-note")).weak().small()).wrap());
        if let Some(error) = &dialog.error {
            ui.add_space(4.0);
            let text = RichText::new(error).color(ui.visuals().error_fg_color);
            ui.add(egui::Label::new(text).wrap());
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let can = dialog.can_submit();
            let clicked = ui
                .add_enabled(can, primary_button(ui, tr!("bisect-start-button"), can))
                .clicked();
            if (clicked || enter) && can {
                actions.push(Action::Bisect(bisect::Action::Submit));
            }
            if ui.add_enabled(!dialog.sending, cancel_button()).clicked() {
                actions.push(Action::Bisect(bisect::Action::CloseDialog));
            }
            if dialog.sending {
                ui.spinner();
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::Bisect(bisect::Action::CloseDialog));
    }
}

/// The tags and branches, to fill the field: a good one is added to those typed, the bad one
/// replaces it.
fn ref_picker(ui: &mut Ui, repo: &RepoView, dialog: &StartDialog, actions: &mut Vec<Action>) {
    let mut names: Vec<&str> = repo
        .refs
        .iter()
        .filter(|r| r.kind == RefKind::Tag && r.target != dialog.id)
        .map(|r| r.short_name())
        .collect();
    names.extend(
        repo.refs
            .iter()
            .filter(|r| r.kind == RefKind::LocalBranch && r.target != dialog.id)
            .map(|r| r.short_name()),
    );
    ui.add_enabled_ui(!dialog.sending && !names.is_empty(), |ui| {
        egui::ComboBox::from_id_salt("bisect-refs")
            .selected_text(tr!("bisect-dialog-pick"))
            .width(120.0)
            .show_ui(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for name in names {
                            if ui.selectable_label(false, name).clicked() {
                                let other = match dialog.side {
                                    Side::Bad if !dialog.other.trim().is_empty() => {
                                        format!("{} {name}", dialog.other.trim())
                                    }
                                    _ => name.to_owned(),
                                };
                                actions.push(Action::Bisect(bisect::Action::Other(other)));
                            }
                        }
                    });
            });
    });
}

/// The bisect entries of a commit's menu: "Bisect: start here as bad…/good…" without a bisect,
/// "Bisect: mark as good/bad/skip" during one (any commit, not only the one to test).
pub(super) fn bisect_items(
    ui: &mut Ui,
    repo: &RepoView,
    id: Oid,
    what: &str,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    ui.separator();
    if let Some(state) = repo.bisect.state() {
        for mark in [BisectMark::Good, BisectMark::Bad, BisectMark::Skip] {
            let label = tr!("bisect-menu-mark", mark = bisect::mark_name(state, mark));
            let response = ui
                .add_enabled(can_write && !repo.bisect.busy(), egui::Button::new(label))
                .on_hover_text(tr!(
                    "bisect-menu-mark-hint",
                    id = id.short(),
                    mark = bisect::mark_name(state, mark)
                ))
                .on_disabled_hover_text(tr!("common-wait"));
            if response.clicked() {
                actions.push(Action::Bisect(bisect::Action::Mark {
                    mark,
                    rev: Some(id),
                }));
                ui.close();
            }
        }
        return;
    }
    let blocked = bisect::start_blocked(&repo.head, repo.status.as_ref());
    for (side, label, hint) in [
        (
            Side::Bad,
            tr!("bisect-menu-start-bad"),
            tr!("bisect-menu-start-bad-hint", id = id.short()),
        ),
        (
            Side::Good,
            tr!("bisect-menu-start-good"),
            tr!("bisect-menu-start-good-hint", id = id.short()),
        ),
    ] {
        let response = ui
            .add_enabled(can_write && blocked.is_none(), egui::Button::new(label))
            .on_hover_text(hint)
            .on_disabled_hover_text(blocked.clone().unwrap_or_else(|| tr!("common-wait")));
        if response.clicked() {
            actions.push(Action::Bisect(bisect::Action::Open {
                side,
                id,
                what: what.to_owned(),
            }));
            ui.close();
        }
    }
}
