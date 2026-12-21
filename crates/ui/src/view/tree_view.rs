//! The files of a commit (S69): the tree in the details panel, a file read-only in the center,
//! the "Restore…" entries and their dialog. State in [`crate::tree`] and [`crate::restore`].

use super::*;
use crate::diff_view;
use crate::file::{self, Mode};
use crate::restore::{self, Phase, Restore, Target};
use crate::tree::{self, Browse, FileDoc, RevFile, Row};
use egui::{Rect, pos2};
use project_domain::RepoPath;
use project_engine::{TreeEntry, TreeKind};

/// Height of a row of the tree.
const TREE_ROW: f32 = 20.0;
/// Indent of each level of the tree.
const INDENT: f32 = 14.0;
/// Height of a line of the file.
const LINE_ROW: f32 = 18.0;
const PAD: f32 = 6.0;

/// The tree of a commit, virtualized: folders open and close in place (their content is read
/// the first time), a click on a file opens it read-only in the center; `open` is that file,
/// highlighted.
pub(super) fn tree_panel(
    ui: &mut Ui,
    browse: &Browse,
    open: Option<&RepoPath>,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    let rows = browse.rows();
    let font = theme::body();
    let text = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    egui::ScrollArea::vertical()
        .id_salt("tree-rows")
        .auto_shrink(false)
        .show_rows(ui, TREE_ROW, rows.len(), |ui, range| {
            let open_row = open.and_then(|path| {
                rows.iter()
                    .position(|r| matches!(r, Row::Entry { entry, .. } if &entry.path == path))
            });
            reveal_open_row(ui, range.start, open_row, TREE_ROW);
            for row in &rows[range] {
                match row {
                    Row::Entry {
                        depth,
                        entry,
                        open: folder_open,
                    } => {
                        let style = RowStyle {
                            font: &font,
                            text,
                            weak,
                        };
                        let selected = open == Some(&entry.path);
                        let row = EntryRow {
                            depth: *depth,
                            entry,
                            open: *folder_open,
                            selected,
                        };
                        entry_row(ui, browse.rev, row, &style, can_write, actions);
                    }
                    Row::Loading { depth } => note_row(ui, *depth, |ui| {
                        ui.spinner();
                        ui.weak(tr!("tree-loading"));
                    }),
                    Row::Empty { depth } => note_row(ui, *depth, |ui| {
                        ui.weak(tr!("tree-empty"));
                    }),
                    Row::Failed {
                        depth,
                        folder,
                        error,
                    } => note_row(ui, *depth, |ui| {
                        ui.colored_label(ui.visuals().error_fg_color, tr!("tree-failed"))
                            .on_hover_text(error);
                        if ui.small_button(tr!("tree-retry")).clicked() {
                            actions.push(Action::Tree(tree::Action::RetryFolder(folder.clone())));
                        }
                    }),
                }
            }
        });
}

struct RowStyle<'a> {
    font: &'a FontId,
    text: Color32,
    weak: Color32,
}

struct EntryRow<'a> {
    depth: usize,
    entry: &'a TreeEntry,
    open: bool,
    selected: bool,
}

/// A row that is not an entry (loading, empty, error), indented under its folder.
fn note_row(ui: &mut Ui, depth: usize, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui(vec2(ui.available_width(), TREE_ROW), |ui| {
        ui.horizontal_centered(|ui| {
            ui.add_space(4.0 + depth as f32 * INDENT + INDENT);
            add(ui);
        });
    });
}

/// The icon of an entry.
fn kind_icon(kind: TreeKind, open: bool) -> &'static str {
    match kind {
        TreeKind::Dir if open => icons::FOLDER_OPEN,
        TreeKind::Dir => icons::FOLDER,
        TreeKind::File => icons::FILE,
        TreeKind::Symlink => icons::LINK,
        TreeKind::Submodule => icons::PACKAGE,
    }
}

/// What an entry is, for its tooltip.
fn kind_name(kind: TreeKind) -> String {
    match kind {
        TreeKind::Dir => tr!("tree-kind-dir"),
        TreeKind::File => tr!("tree-kind-file"),
        TreeKind::Symlink => tr!("tree-kind-symlink"),
        TreeKind::Submodule => tr!("tree-kind-submodule"),
    }
}

fn entry_row(
    ui: &mut Ui,
    rev: Oid,
    row: EntryRow<'_>,
    style: &RowStyle<'_>,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    let EntryRow {
        depth,
        entry,
        open,
        selected,
    } = row;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), TREE_ROW), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    theme::focus_ring(ui, &response, rect);
    let painter = ui.painter_at(rect);
    let mid = rect.center().y;
    let mut x = rect.left() + 4.0 + depth as f32 * INDENT;
    if entry.kind == TreeKind::Dir {
        let caret = if open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        painter.text(
            pos2(x + INDENT / 2.0, mid),
            Align2::CENTER_CENTER,
            caret,
            icons::font(11.0),
            style.weak,
        );
    }
    x += INDENT;
    let icon_colour = match entry.kind {
        TreeKind::Dir => ui.visuals().hyperlink_color,
        _ => style.weak,
    };
    painter.text(
        pos2(x + 8.0, mid),
        Align2::CENTER_CENTER,
        kind_icon(entry.kind, open),
        icons::font(14.0),
        icon_colour,
    );
    x += 20.0;
    // On the right: the size of a file, the commit of a submodule.
    let mut right = rect.right() - 4.0;
    let tail = match entry.kind {
        TreeKind::File | TreeKind::Symlink => entry.size.map(crate::clean::size_text),
        TreeKind::Submodule => Some(entry.oid.short()),
        TreeKind::Dir => None,
    };
    if let Some(tail) = tail {
        let galley = painter.layout_no_wrap(tail, theme::small(), style.weak);
        right -= galley.size().x;
        painter.galley(pos2(right, mid - galley.size().y / 2.0), galley, style.weak);
        right -= 8.0;
    }
    let mut job = egui::text::LayoutJob::single_section(
        entry.name.to_string_lossy().into_owned(),
        egui::TextFormat::simple(style.font.clone(), style.text),
    );
    job.wrap.max_width = (right - x).max(10.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = painter.layout_job(job);
    painter.galley(pos2(x, mid - galley.size().y / 2.0), galley, style.text);

    let path = entry.path.to_string_lossy().into_owned();
    let hint = match entry.kind {
        TreeKind::Dir => tr!("tree-dir-hint", path = path.as_str()),
        TreeKind::File | TreeKind::Symlink => tr!(
            "tree-file-hint",
            path = path.as_str(),
            kind = kind_name(entry.kind)
        ),
        TreeKind::Submodule => tr!(
            "tree-submodule-hint",
            path = path.as_str(),
            id = entry.oid.to_string()
        ),
    };
    let response = response.on_hover_text(hint);
    let openable = matches!(entry.kind, TreeKind::File | TreeKind::Symlink);
    if response.clicked() {
        match entry.kind {
            TreeKind::Dir => actions.push(Action::Tree(tree::Action::Toggle(entry.path.clone()))),
            TreeKind::File | TreeKind::Symlink => {
                actions.push(Action::Tree(tree::Action::Open(entry.path.clone())));
            }
            TreeKind::Submodule => {}
        }
    }
    if openable {
        response.context_menu(|ui| {
            if ui.button(tr!("tree-open")).clicked() {
                actions.push(Action::Tree(tree::Action::Open(entry.path.clone())));
                ui.close();
            }
            ui.separator();
            file_menu_entries(ui, &entry.path, Some(rev), None, actions);
            ui.separator();
            let target = Target::at(entry.path.clone(), rev);
            restore_entry(ui, false, Ok(target), can_write, actions);
        });
    }
}

/// "Restore this version…" (`before`: "Restore the version before this commit…") in a menu:
/// off with the reason when `target` is one, or while a write runs or a dialog is open.
fn restore_entry(
    ui: &mut Ui,
    before: bool,
    target: Result<Target, String>,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    let label = if before {
        tr!("restore-before")
    } else {
        tr!("restore-this")
    };
    let (hint, off) = match &target {
        Ok(t) => {
            let path = t.path.to_string_lossy().into_owned();
            let id = t.commit.short();
            let hint = if before {
                tr!("restore-before-hint", path = path, id = id)
            } else {
                tr!("restore-this-hint", path = path, id = id)
            };
            (hint, (!can_write).then(wait))
        }
        Err(why) => (String::new(), Some(why.clone())),
    };
    let button = ui
        .add_enabled(off.is_none(), egui::Button::new(label))
        .on_hover_text(hint)
        .on_disabled_hover_text(off.unwrap_or_default());
    if button.clicked() {
        if let Ok(target) = target {
            actions.push(Action::Restore(restore::Action::Start(target)));
        }
        ui.close();
    }
}

/// Both restore entries of a file changed by a commit.
pub(super) fn restore_entries(
    ui: &mut Ui,
    this: Result<Target, String>,
    before: Result<Target, String>,
    can_write: bool,
    actions: &mut Vec<Action>,
) {
    restore_entry(ui, false, this, can_write, actions);
    restore_entry(ui, true, before, can_write, actions);
}

/// A file of a commit, read-only, in place of the graph: bar with the file, Blame, History and
/// "Restore this version…", then its text with line numbers (or what replaces it).
pub(crate) fn rev_file_view(
    ui: &mut Ui,
    file: &RevFile,
    can_write: bool,
    colour: bool,
    actions: &mut Vec<Action>,
) {
    file_toolbar(ui, file, can_write, actions);
    ui.separator();
    match file.doc() {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("tree-file-loading"));
            });
        }
        Some(Err(error)) => {
            ui.add(
                egui::Label::new(RichText::new(error).color(ui.visuals().error_fg_color)).wrap(),
            );
            if ui.button(tr!("tree-retry")).clicked() {
                actions.push(Action::Tree(tree::Action::RetryFile));
            }
        }
        Some(Ok(doc)) => {
            notices(ui, doc);
            if !doc.lines.is_empty() {
                lines(ui, doc, colour);
            }
        }
    }
}

fn file_toolbar(ui: &mut Ui, file: &RevFile, can_write: bool, actions: &mut Vec<Action>) {
    // Wrapped: in a narrow center the buttons go on a second line instead of over the name.
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr!("tree-file-close"))
            .on_hover_text(tr!("tree-file-close-hint"))
            .clicked()
        {
            actions.push(Action::Tree(tree::Action::CloseFile));
        }
        ui.separator();
        ui.add(
            egui::Label::new(RichText::new(file.path.to_string_lossy()).strong()).selectable(false),
        );
        ui.weak(tr!("tree-file-at", id = file.rev.short()))
            .on_hover_text(file.rev.to_string());
        ui.separator();
        let open = |mode| {
            Action::File(file::Action::Open {
                path: file.path.clone(),
                rev: Some(file.rev),
                mode,
            })
        };
        if ui
            .button(tr!("file-menu-blame"))
            .on_hover_text(tr!("file-menu-blame-hint-commit", id = file.rev.short()))
            .clicked()
        {
            actions.push(open(Mode::Blame));
        }
        if ui
            .button(tr!("file-menu-history"))
            .on_hover_text(tr!("file-menu-history-hint-commit", id = file.rev.short()))
            .clicked()
        {
            actions.push(open(Mode::History));
        }
        let restore = ui
            .add_enabled(can_write, egui::Button::new(tr!("restore-this")))
            .on_hover_text(tr!(
                "restore-this-hint",
                path = file.path.to_string_lossy().into_owned(),
                id = file.rev.short()
            ))
            .on_disabled_hover_text(wait());
        if restore.clicked() {
            let target = Target::at(file.path.clone(), file.rev);
            actions.push(Action::Restore(restore::Action::Start(target)));
        }
    });
}

/// What the text does not show: binary, truncated, LFS pointer, link, invalid UTF-8, empty.
fn notices(ui: &mut Ui, doc: &FileDoc) {
    let content = &doc.content;
    let size = crate::clean::size_text(content.size);
    let mut lines: Vec<String> = Vec::new();
    if content.binary {
        lines.push(tr!("tree-file-binary", size = size.as_str()));
    } else if content.text.as_deref().is_none_or(str::is_empty) && !content.truncated {
        lines.push(tr!("tree-file-empty"));
    }
    if content.truncated {
        let shown = crate::clean::size_text(project_engine::DEFAULT_SHOW_BYTES);
        lines.push(tr!(
            "tree-file-truncated",
            shown = shown,
            size = size.as_str()
        ));
    }
    if content.lfs_pointer {
        lines.push(tr!("tree-file-lfs"));
    }
    if doc.is_link() {
        lines.push(tr!("tree-file-link"));
    }
    if content.lossy {
        lines.push(tr!("tree-file-lossy"));
    }
    for line in lines {
        ui.add(egui::Label::new(RichText::new(line).color(ui.visuals().warn_fg_color)).wrap());
    }
    if !doc.lines.is_empty() && (content.binary || content.truncated || content.lfs_pointer) {
        ui.add_space(2.0);
    }
}

/// The lines with their numbers, virtualized; the numbers stay visible when scrolling sideways.
fn lines(ui: &mut Ui, doc: &FileDoc, colour: bool) {
    let mono = theme::mono();
    let char_w = ui.ctx().fonts_mut(|f| f.glyph_width(&mono, '0'));
    let gutter_w = doc.number_width as f32 * char_w + 2.0 * PAD;
    let content_w = gutter_w + PAD + (doc.max_cols + 4) as f32 * char_w;
    let colours = diff_view::CodeColours {
        text: ui.visuals().text_color(),
        weak: ui.visuals().weak_text_color(),
        dark: ui.visuals().dark_mode,
    };
    let gutter_bg = ui.visuals().panel_fill;
    egui::ScrollArea::both()
        .id_salt("tree-file-lines")
        .auto_shrink(false)
        .show_rows(ui, LINE_ROW, doc.lines.len(), |ui, range| {
            let width = content_w.max(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for index in range {
                let (rect, _) = ui.allocate_exact_size(vec2(width, LINE_ROW), Sense::hover());
                let mid = rect.center().y;
                let painter = ui.painter();
                let code = doc.colours.line(0, index).filter(|_| colour);
                let job = diff_view::line_job(
                    &doc.lines[index],
                    code.unwrap_or_default(),
                    &mono,
                    colours,
                );
                let galley = painter.layout_job(job);
                painter.galley(
                    pos2(rect.left() + gutter_w + PAD, mid - galley.size().y / 2.0),
                    galley,
                    colours.text,
                );
                let left = rect.left().max(ui.clip_rect().left());
                let gutter = Rect::from_min_size(pos2(left, rect.top()), vec2(gutter_w, LINE_ROW));
                painter.rect_filled(gutter, 0.0, gutter_bg);
                painter.text(
                    pos2(gutter.right() - PAD, mid),
                    Align2::RIGHT_CENTER,
                    (index + 1).to_string(),
                    mono.clone(),
                    colours.weak,
                );
            }
        });
}

/// The dialog of a restore: the engine's text and "Restore" (a click only: Enter never
/// restores, "Cancel" has the focus), or the engine's refusal with "Close".
pub(crate) fn restore_dialog(ctx: &egui::Context, restore: &Restore, actions: &mut Vec<Action>) {
    let modal = egui::Modal::new(egui::Id::unique("restore-dialog")).show(ctx, |ui| {
        ui.set_max_width(480.0);
        ui.heading(restore.target.title());
        ui.add_space(6.0);
        match &restore.phase {
            Phase::Refused { message } => {
                ui.strong(tr!("restore-refused"));
                ui.add(
                    egui::Label::new(RichText::new(message).color(ui.visuals().error_fg_color))
                        .wrap(),
                );
                ui.add_space(10.0);
                let close = ui.button(tr!("restore-close"));
                if ui.memory(|m| m.focused().is_none()) {
                    close.request_focus();
                }
                if close.clicked() {
                    actions.push(Action::Restore(restore::Action::Cancel));
                }
            }
            Phase::Confirm { reason } => {
                ui.add(egui::Label::new(reason.as_str()).wrap());
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(tr!("restore-body")).weak()).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let button = danger_button(ui, tr!("restore-button"));
                    if ui.add(button).clicked() && !enter {
                        actions.push(Action::Restore(restore::Action::Confirm));
                    }
                    let cancel = ui.add(cancel_button());
                    if ui.memory(|m| m.focused().is_none()) {
                        cancel.request_focus();
                    }
                    if cancel.clicked() {
                        actions.push(Action::Restore(restore::Action::Cancel));
                    }
                });
            }
            Phase::Checking | Phase::Sending => {}
        }
    });
    if modal.should_close() {
        actions.push(Action::Restore(restore::Action::Cancel));
    }
}
