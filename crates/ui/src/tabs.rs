//! Several repos open in tabs, the recent repos and their persistence between launches.
//!
//! Each [`Tab`] has its own executor and `Session`: undo/redo journals stay per repo and the
//! results of a tab not shown keep landing in it. What is saved (eframe storage): the paths of the
//! open tabs, the one shown and the recent repos; at startup the tabs reopen.

use crate::clone::{self, CloneBox, Received};
use crate::credentials::CredentialBox;
use crate::executor::{Executor, Wake};
use crate::identity::{self, IdentityBox};
use crate::keys::{self, Command};
use crate::settings::{self, Change, Scale, Section, Settings, SettingsBox};
use crate::{Tab, view};
use project_domain::RepoPath;
use project_engine::{NoDialog, Platform, Registry, RepoOpener, Session};
use project_i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The actions of this area, applied by [`App`].
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Dialog to choose the repo folder.
    PickFolder,
    /// Opens the repo in a tab: a new one, the empty one shown, or the one where it is already open.
    Open(String),
    /// The "Open repository" dialog with the path to type, in place of the system's folder
    /// dialog.
    OpenByPath,
    /// The path typed in that dialog.
    PathText(String),
    /// Closes that dialog.
    ClosePath,
    /// Shows the tab at that index.
    SwitchTab(usize),
    /// Closes the tab at that index (not while it is writing).
    CloseTab(usize),
    /// Drops from the recent list the repos whose folder no longer exists.
    ForgetMissing,
    /// Shows the folder of the repo shown in the system's file manager.
    ShowFolder,
    /// Opens a terminal in the folder of the repo shown.
    OpenTerminal,
    /// Opens that file of the working tree of the repo shown in the external editor (S60).
    OpenFile(RepoPath),
    /// Shows the folder of that file of the working tree in the system's file manager.
    ShowFileFolder(RepoPath),
    /// Opens the submodule at that path of the repo shown in a tab (S62).
    OpenSubmodule(RepoPath),
    /// Shows the folder of the submodule at that path in the system's file manager.
    ShowSubmoduleFolder(RepoPath),
    /// Shows that folder (absolute: a linked worktree, S64) in the system's file manager.
    ShowWorktreeFolder(String),
    /// "Browse…" of the "New worktree" dialog of the tab shown: the folder goes in its field.
    PickWorktreeFolder,
    /// Opens that window of the Help menu, or closes the one open.
    Help(Option<view::Help>),
}

/// Key of the state in the eframe storage.
const KEY: &str = "tabs";

/// How many recent repos are remembered.
const MAX_RECENT: usize = 10;

/// Seconds between two checks of which recent folders still exist.
const CHECK_EVERY: f64 = 1.0;

/// Seconds within which a second click makes a double click: the default of Windows.
const DOUBLE_CLICK_DELAY: f64 = 0.5;

/// What survives between one launch and the next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Paths of the open tabs, in order.
    tabs: Vec<String>,
    /// Index in `tabs` of the tab shown.
    active: usize,
    /// Most recent first.
    recent: Vec<String>,
}

pub struct App {
    tabs: Vec<Tab>,
    /// Index in `tabs` of the tab shown; there is always at least one tab.
    active: usize,
    /// Repos opened successfully, most recent first.
    recent: Vec<String>,
    /// The recent repos whose folder no longer exists, as of the last check that answered.
    missing: HashSet<String>,
    /// The check of the recent folders in progress and its answer: it touches the disk (a folder
    /// on a network drive that does not answer would freeze the window), so it runs as a job.
    missing_check: MissingCheck,
    /// When `missing` was computed (egui time, seconds); `None`: to compute again.
    checked_at: Option<f64>,
    /// The id of the next tab created (see `Tab::id`).
    next_id: u64,
    platform: Arc<dyn Platform>,
    opener: Arc<dyn RepoOpener>,
    wake: Wake,
    /// Folder chosen in the dialog, and what for: it arrives from a callback, on desktop from
    /// another thread when the dialog closes.
    picked: Arc<Mutex<Option<Picked>>>,
    /// The "Open repository" dialog with the path to type: open from the File menu, or on its
    /// own when the system's folder dialog cannot be shown.
    path_dialog: Option<PathDialog>,
    /// A folder dialog is open: a second "Open…" does nothing until it closes.
    picking: Arc<AtomicBool>,
    /// The state last written to the storage: written again only when it changes.
    saved: Saved,
    /// Whether the window had focus in the last frame (`None`: not known yet).
    focused: Option<bool>,
    /// Who draws the window frame: with [`view::WindowFrame::Custom`] the menu bar is also the
    /// title bar.
    frame: view::WindowFrame,
    /// The "Clone…"/"New repository…" dialog.
    clone: CloneBox,
    /// The tab, not shown yet, whose session runs `repo.clone`/`repo.init`: it joins the tabs when
    /// the new repo is open.
    cloning: Option<Tab>,
    /// Theme, language, diff layout.
    settings: Settings,
    /// The settings last written to the storage (`None`: never written): written again only when
    /// they change.
    settings_saved: Option<Settings>,
    /// The "Settings…" window.
    settings_box: SettingsBox,
    /// Its "Git" section: git's name and email, read and saved on the tab shown.
    identity: IdentityBox,
    /// The questions of git and ssh for the user (S52), one modal at a time.
    credentials: CredentialBox,
    /// The window of the Help menu that is open.
    help: Option<view::Help>,
}

/// What a folder dialog was for and how it ended: the folder, or the dialog that could not be
/// shown (one closed without a choice leaves nothing).
type Picked = (Pick, Result<String, NoDialog>);

/// The in-app "Open repository" dialog: the path of the folder is typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PathDialog {
    pub path: String,
    /// Why it opened on its own (the system's dialog did not), to show in it.
    pub note: Option<String>,
}

impl PathDialog {
    /// The path to open: what was typed without the spaces around it, if anything is left.
    pub fn target(&self) -> Option<&str> {
        Some(self.path.trim()).filter(|p| !p.is_empty())
    }
}

/// What to tell the user when the system's folder dialog could not be shown.
fn no_dialog_text(no_dialog: &NoDialog) -> String {
    if no_dialog.needs.is_empty() {
        tr!("tabs-folder-dialog-failed")
    } else {
        tr!(
            "tabs-folder-dialog-failed-needs",
            needs = no_dialog.needs.join(", ")
        )
    }
}

/// What the folder chosen in the dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    /// "Open…": the repo opens in a tab.
    Open,
    /// "Browse…" of the clone dialog: the destination.
    Destination,
    /// "Browse…" of the "New worktree" dialog of the tab with that id.
    Worktree(u64),
}

impl App {
    /// `opener` opens repositories: `CliOpener` in the app, `MemoryOpener` in tests. The tabs of
    /// the previous launch reopen in the background; `repo`, if present, opens in one more tab (or
    /// shows the one where it is already open).
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        platform: Arc<dyn Platform>,
        opener: Arc<dyn RepoOpener>,
        repo: Option<String>,
    ) -> Self {
        crate::icons::install(&cc.egui_ctx);
        crate::theme::install_text_styles(&cc.egui_ctx);
        // egui's 0.3 s is shorter than what the systems allow (500 ms by default on Windows):
        // a calm double click was read as two clicks.
        cc.egui_ctx
            .options_mut(|o| o.input_options.max_double_click_delay = DOUBLE_CLICK_DELAY);
        let ctx = cc.egui_ctx.clone();
        let wake: Wake = Arc::new(move || ctx.request_repaint());
        let saved = cc
            .storage
            .and_then(|s| eframe::get_value::<Saved>(s, KEY))
            .unwrap_or_default();
        let settings = Settings::load(cc.storage, &cc.egui_ctx);
        let stored = cc
            .storage
            .and_then(|s| eframe::get_value::<Settings>(s, settings::KEY));
        let mut app = Self::restore(platform, opener, wake, saved, repo);
        app.set_settings(&cc.egui_ctx, settings, stored);
        app
    }

    /// Applies `settings` (theme and language at once); `stored`: what the storage holds.
    fn set_settings(&mut self, ctx: &egui::Context, settings: Settings, stored: Option<Settings>) {
        settings.apply(ctx, self.platform.as_ref());
        self.settings = settings;
        self.settings_saved = stored;
        self.share_diff_options();
    }

    /// Gives every tab the diff options of the settings (S66): a tab whose options change reads
    /// its open diff again.
    fn share_diff_options(&mut self) {
        let options = self.settings.diff_options();
        for tab in &mut self.tabs {
            tab.set_diff_options(options);
        }
    }

    /// Who draws the window frame (default: the platform).
    #[must_use]
    pub fn with_window_frame(mut self, frame: view::WindowFrame) -> Self {
        self.frame = frame;
        self
    }

    /// The questions of git and ssh for the user, from
    /// [`CredentialDialog::connect`](crate::CredentialDialog::connect) (`None`: none ever come).
    #[must_use]
    pub fn with_credentials(mut self, credentials: Option<CredentialBox>) -> Self {
        if let Some(credentials) = credentials {
            self.credentials = credentials;
        }
        self
    }

    fn restore(
        platform: Arc<dyn Platform>,
        opener: Arc<dyn RepoOpener>,
        wake: Wake,
        saved: Saved,
        repo: Option<String>,
    ) -> Self {
        let mut app = Self {
            tabs: Vec::new(),
            active: 0,
            recent: saved.recent.clone(),
            missing: HashSet::new(),
            missing_check: MissingCheck::default(),
            checked_at: None,
            next_id: 0,
            platform,
            opener,
            wake,
            picked: Arc::default(),
            path_dialog: None,
            picking: Arc::default(),
            saved: saved.clone(),
            focused: None,
            frame: view::WindowFrame::Native,
            clone: CloneBox::default(),
            cloning: None,
            settings: Settings::default(),
            settings_saved: Some(Settings::default()),
            settings_box: SettingsBox::default(),
            identity: IdentityBox::default(),
            credentials: CredentialBox::default(),
            help: None,
        };
        for path in &saved.tabs {
            let mut tab = app.new_tab();
            tab.open(path.clone());
            app.tabs.push(tab);
        }
        if app.tabs.is_empty() {
            let tab = app.new_tab();
            app.tabs.push(tab);
        }
        app.active = saved.active.min(app.tabs.len() - 1);
        if let Some(path) = repo {
            app.open(path);
        }
        app
    }

    fn new_tab(&mut self) -> Tab {
        let id = self.next_id;
        self.next_id += 1;
        let mut tab = Tab::new(
            id,
            Executor::new(
                Session::new(Arc::clone(&self.opener)),
                Registry::builtin(),
                Arc::clone(&self.platform),
                Arc::clone(&self.wake),
            ),
        );
        tab.set_diff_options(self.settings.diff_options());
        tab
    }

    /// Shows the tab where `path` is open (or opening); otherwise opens it in the empty tab shown
    /// or in a new tab.
    fn open(&mut self, path: String) {
        if let Some(index) = self.tabs.iter().position(|t| t.path() == Some(&path)) {
            self.active = index;
            return;
        }
        if !self.tabs[self.active].is_empty() {
            let tab = self.new_tab();
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.tabs[self.active].open(path);
    }

    /// Closes tab `index`, not while it is writing: the write would go on without anyone
    /// showing its outcome.
    fn close(&mut self, index: usize) {
        if self
            .tabs
            .get(index)
            .is_none_or(|t| t.executor.writing().is_some())
        {
            return;
        }
        self.remove(index);
    }

    fn remove(&mut self, index: usize) {
        self.tabs[index].stop_search();
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            let tab = self.new_tab();
            self.tabs.push(tab);
        }
        self.active = after_close(self.active, index, self.tabs.len());
    }

    /// Collects the results of every tab, shown or not, and the repos just opened: they enter the
    /// recent list; the same repo already open in another tab (reached by another path) closes the
    /// new tab and shows the other one.
    /// Opens the next question of git or ssh. A question whose command has ended (stopped with
    /// "Stop" while it was asking: git is gone) is closed with no answer.
    fn receive_credentials(&mut self, ctx: &egui::Context) {
        if self.credentials.stale() && self.credentials.cancel() {
            forget_field(ctx);
        }
        self.credentials.receive();
    }

    fn receive(&mut self) {
        let folder = self.picked.lock().unwrap_or_else(|e| e.into_inner()).take();
        match folder {
            Some((what, Err(no_dialog))) => self.no_folder_dialog(what, &no_dialog),
            Some((Pick::Open, Ok(folder))) => self.open(folder),
            Some((Pick::Destination, Ok(folder))) => self.clone.set_folder(&folder),
            Some((Pick::Worktree(id), Ok(folder))) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.worktree_folder(&folder);
                }
            }
            None => {}
        }
        self.receive_clone();
        let mut new_worktrees = Vec::new();
        let mut identity_saved = false;
        for tab in &mut self.tabs {
            tab.receive();
            // The answers of the "Git" section of the settings, in the status bar of their tab.
            for done in std::mem::take(&mut tab.identity_done) {
                match self.identity.receive(tab.id, done) {
                    identity::Received::Saved(notice) => {
                        tab.error.clear();
                        tab.notice.set(notice);
                        identity_saved = true;
                    }
                    identity::Received::Failed(message) => {
                        tab.notice.clear();
                        tab.error = message;
                    }
                    identity::Received::Read | identity::Received::Nothing => {}
                }
            }
            tab.request_operation();
            tab.request_bisect();
            // No repository there any more: it leaves the recent list.
            if let Some(path) = tab.not_found.take() {
                self.recent.retain(|p| *p != path);
            }
            new_worktrees.extend(tab.open_worktree.take());
        }
        // A worktree just created (S64) opens in a new tab.
        for path in new_worktrees {
            self.open(path);
        }
        // The name and email for all repositories are those of every tab.
        if identity_saved {
            self.tabs.iter_mut().for_each(Tab::identity_saved);
        }
        let mut index = 0;
        while index < self.tabs.len() {
            let Some(path) = self.tabs[index].opened.take() else {
                index += 1;
                continue;
            };
            remember(&mut self.recent, &path);
            let wake = Arc::clone(&self.wake);
            self.tabs[index].auto.start(&*self.platform, &path, wake);
            let paths: Vec<_> = self.tabs.iter().map(|t| t.repo_path()).collect();
            match twin(&paths, index) {
                Some(other) => {
                    let shown = self.active == index;
                    self.remove(index);
                    if shown {
                        self.active = if other > index { other - 1 } else { other };
                    }
                }
                None => index += 1,
            }
        }
    }

    /// The answer of `repo.clone`/`repo.init`: the new repo, open in the session of the tab that
    /// ran it, is shown in that tab (in place of the empty tab shown, or as a new one); the loop of
    /// [`App::receive`] then puts it in the recent list. Failed or cancelled: the tab goes away,
    /// the dialog shows why.
    fn receive_clone(&mut self) {
        let Some(tab) = &mut self.cloning else {
            return;
        };
        tab.receive();
        let Some(done) = tab.clone_done.take() else {
            return;
        };
        let received =
            self.clone
                .receive(done.ticket, done.result, done.error_kind, done.error_detail);
        let Some(mut tab) = self.cloning.take() else {
            return;
        };
        if let Received::Opened { value, notice } = received {
            tab.created(value, notice);
            if self.tabs[self.active].is_empty() {
                self.tabs[self.active] = tab;
            } else {
                self.tabs.push(tab);
                self.active = self.tabs.len() - 1;
            }
        }
    }

    /// The system's folder dialog could not be shown: the status bar says so and what it needs
    /// (it used to do nothing at all). "Open…" goes on with the dialog where the path is typed;
    /// the "Browse…" of a dialog has its own field for that.
    fn no_folder_dialog(&mut self, what: Pick, no_dialog: &NoDialog) {
        let text = no_dialog_text(no_dialog);
        log::error!("{text}");
        if what == Pick::Open {
            let dialog = self.path_dialog.get_or_insert_with(PathDialog::default);
            dialog.note = Some(text.clone());
        }
        self.tabs[self.active].error = text;
    }

    /// The folder dialog, one at a time: the choice arrives in `picked` with `what`.
    fn pick_folder(&mut self, ctx: &egui::Context, what: Pick) {
        if self.picking.swap(true, Ordering::AcqRel) {
            return;
        }
        let picked = Arc::clone(&self.picked);
        // Cleared when the callback is called or dropped (a platform that cannot show
        // the dialog): "Open…" never stays dead.
        let picking = Picking(Arc::clone(&self.picking));
        let ctx = ctx.clone();
        self.platform.pick_folder(Box::new(move |folder| {
            // A dialog closed without a choice leaves nothing.
            if let Some(folder) = folder.transpose() {
                *picked.lock().unwrap_or_else(|e| e.into_inner()) = Some((what, folder));
            }
            drop(picking);
            ctx.request_repaint();
        }));
    }

    fn apply(&mut self, ctx: &egui::Context, action: crate::Action) {
        match action {
            crate::Action::Tabs(action) => self.apply_tabs(ctx, action),
            crate::Action::Clone(action) => self.apply_clone(ctx, action),
            crate::Action::Settings(action) => self.apply_settings(ctx, action),
            crate::Action::Credentials(action) => {
                if self.credentials.apply(action) {
                    forget_field(ctx);
                }
            }
            action => self.tabs[self.active].apply(action),
        }
    }

    fn apply_tabs(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::PickFolder => self.pick_folder(ctx, Pick::Open),
            Action::Open(path) => {
                self.path_dialog = None;
                self.open(path);
            }
            Action::OpenByPath => {
                self.path_dialog.get_or_insert_with(PathDialog::default);
            }
            Action::PathText(path) => {
                if let Some(dialog) = &mut self.path_dialog {
                    dialog.path = path;
                }
            }
            Action::ClosePath => self.path_dialog = None,
            Action::SwitchTab(index) => {
                if index < self.tabs.len() {
                    self.active = index;
                }
            }
            Action::CloseTab(index) => self.close(index),
            Action::ForgetMissing => {
                prune(&mut self.recent, &self.missing);
                self.missing.clear();
            }
            Action::ShowFolder => {
                self.launch(None, |platform, folder| platform.show_folder(folder));
            }
            Action::OpenTerminal => {
                self.launch(None, |platform, folder| platform.open_terminal(folder));
            }
            Action::OpenFile(path) => {
                let editor = self.settings.editor.clone();
                self.launch(Some(&path), |platform, file| {
                    platform.open_file(file, &editor)
                });
            }
            Action::ShowFileFolder(path) => self.launch(Some(&path), |platform, file| {
                platform.show_folder(file.parent().unwrap_or(file))
            }),
            Action::ShowSubmoduleFolder(path) => {
                self.launch(Some(&path), |platform, folder| platform.show_folder(folder));
            }
            Action::ShowWorktreeFolder(folder) => {
                let tab = &mut self.tabs[self.active];
                let folder = Path::new(&folder);
                // Absolute, as `worktree.list` gives it: never taken for an option.
                let result = if folder.is_absolute() {
                    self.platform.show_folder(folder)
                } else {
                    Err(std::io::ErrorKind::InvalidInput.into())
                };
                match result {
                    Ok(()) => tab.error.clear(),
                    Err(e) => {
                        log::error!("{}: {e}", folder.display());
                        tab.error = tr!("title-bar-launch-failed", error = e.to_string());
                    }
                }
            }
            Action::PickWorktreeFolder => {
                let id = self.tabs[self.active].id;
                self.pick_folder(ctx, Pick::Worktree(id));
            }
            Action::Help(help) => self.help = help,
            Action::OpenSubmodule(path) => {
                let tab = &mut self.tabs[self.active];
                let Some(root) = tab.repo_path().map(Path::new) else {
                    return;
                };
                match absolute_file(root, &path) {
                    Ok(folder) => self.open(folder.to_string_lossy().into_owned()),
                    Err(e) => tab.error = tr!("title-bar-launch-failed", error = e.to_string()),
                }
            }
        }
    }

    /// Starts a program of the system on the folder of the repo shown, or on its `file`, as an
    /// absolute path (never starting with `-`); if it does not start, the error goes in the tab's
    /// status bar.
    fn launch(
        &mut self,
        file: Option<&RepoPath>,
        run: impl FnOnce(&dyn Platform, &Path) -> std::io::Result<()>,
    ) {
        let tab = &mut self.tabs[self.active];
        let Some(root) = tab.repo_path().map(Path::new) else {
            return;
        };
        let target = match file {
            None => Ok(root.to_path_buf()),
            Some(file) => absolute_file(root, file),
        };
        let result = target.and_then(|target| {
            run(self.platform.as_ref(), &target).map_err(|e| {
                log::error!("{}: {e}", target.display());
                e
            })
        });
        match result {
            Ok(()) => tab.error.clear(),
            Err(e) => tab.error = tr!("title-bar-launch-failed", error = e.to_string()),
        }
    }

    fn apply_clone(&mut self, ctx: &egui::Context, action: clone::Action) {
        match action {
            clone::Action::Open(kind) => {
                let base = clone_base(&self.recent, self.platform.home_folder());
                self.clone.open(kind, base);
            }
            clone::Action::Fields(fields) => self.clone.set_fields(fields),
            clone::Action::Browse => self.pick_folder(ctx, Pick::Destination),
            clone::Action::Submit => {
                if self.cloning.is_some() {
                    return;
                }
                let Some((command, params)) = self.clone.submit() else {
                    return;
                };
                let mut tab = self.new_tab();
                let ticket = tab.create_repo(command, params);
                self.clone.started(ticket);
                self.cloning = Some(tab);
            }
            clone::Action::Cancel => {
                if let (Some(ticket), Some(tab)) = (self.clone.cancel(), &self.cloning) {
                    tab.executor.cancel(ticket);
                }
            }
            clone::Action::Close => self.clone.close(),
        }
    }

    fn apply_settings(&mut self, ctx: &egui::Context, action: settings::Action) {
        match action {
            settings::Action::Open => {
                self.settings_box.open = true;
                if self.settings_box.section == Section::Git {
                    self.identity.show();
                }
            }
            settings::Action::Close => {
                self.settings_box.open = false;
                self.identity.close();
            }
            settings::Action::Section(section) => {
                if section == Section::Git && self.settings_box.section != section {
                    self.identity.show();
                }
                self.settings_box.section = section;
            }
            settings::Action::SetIdentity => {
                self.settings_box.open = true;
                self.settings_box.section = Section::Git;
                self.identity.show_focused();
            }
            settings::Action::Identity(identity::Action::Save) => self.save_identity(),
            settings::Action::Identity(action) => self.identity.apply(action),
            settings::Action::Change(change) => {
                let mut settings = self.settings.clone();
                settings.change(change);
                if settings != self.settings {
                    settings.apply(ctx, self.platform.as_ref());
                    self.settings = settings;
                    self.share_diff_options();
                }
            }
        }
    }

    /// "Save" of the "Git" section: `config.set_identity` on the tab shown, unless it is
    /// already writing (the button is disabled then).
    fn save_identity(&mut self) {
        let tab = &mut self.tabs[self.active];
        if tab.executor.writing().is_some() {
            return;
        }
        if let Some(params) = self.identity.save() {
            let ticket = tab.save_identity(params);
            self.identity.sending(tab.id, ticket);
        }
    }

    /// While the "Git" section is shown: reads git's name and email on the tab shown when the
    /// section was just opened, or when it still shows those of another tab or repo. Not a
    /// read per frame: [`IdentityBox::wants`] is true once.
    fn follow_identity(&mut self) {
        if !self.settings_box.open || self.settings_box.section != Section::Git {
            return;
        }
        let tab = &mut self.tabs[self.active];
        let context = identity::Context {
            tab: tab.id,
            repo: tab.repo_path().map(str::to_owned),
        };
        if self.identity.wants(&context) {
            let ticket = tab.read_identity();
            self.identity.reading(context, ticket);
        }
    }

    /// The tabs with a repo open or opening (not those whose opening failed).
    fn state(&self) -> Saved {
        let mut tabs = Vec::new();
        let mut active = 0;
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(path) = tab.path() {
                if index == self.active {
                    active = tabs.len();
                }
                tabs.push(path.to_owned());
            }
        }
        Saved {
            tabs,
            active,
            recent: self.recent.clone(),
        }
    }

    /// Writes the state as soon as it changes: the app can be closed without `save` being called
    /// (a killed process, `make desktop-stop`).
    fn persist(&mut self, mut storage: Option<&mut (dyn eframe::Storage + '_)>) {
        let mut changed = false;
        let state = self.state();
        if state != self.saved {
            if let Some(storage) = storage.as_deref_mut() {
                eframe::set_value(storage, KEY, &state);
                changed = true;
            }
            self.saved = state;
        }
        if self.settings_saved.as_ref() != Some(&self.settings) {
            if let Some(storage) = storage.as_deref_mut() {
                eframe::set_value(storage, settings::KEY, &self.settings);
                changed = true;
            }
            self.settings_saved = Some(self.settings.clone());
        }
        if let Some(storage) = storage
            && changed
        {
            storage.flush();
        }
    }

    /// Asks again which recent folders are missing, at most every [`CHECK_EVERY`] seconds and
    /// one check at a time: each one touches the disk, so it runs as a job and its answer is
    /// collected here on a later frame (at once, where the platform runs jobs inside `spawn`).
    fn check_missing(&mut self, now: f64) {
        let due = self
            .checked_at
            .is_none_or(|t| now - t >= CHECK_EVERY || now < t);
        if due && !self.missing_check.running.swap(true, Ordering::AcqRel) {
            self.checked_at = Some(now);
            let recent = self.recent.clone();
            let found = Arc::clone(&self.missing_check.found);
            // Cleared when the job ends or is dropped: a check that never ran does not stop the
            // next ones.
            let checking = Checking(Arc::clone(&self.missing_check.running));
            let wake = Arc::clone(&self.wake);
            self.platform.spawn(Box::new(move || {
                let answer = missing(&recent, |p| Path::new(p).is_dir());
                *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(answer);
                drop(checking);
                wake();
            }));
        }
        let found = &self.missing_check.found;
        if let Some(found) = found.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.missing = found;
        }
    }

    /// The recent list for the menus, with the missing folders marked.
    fn recent_view(&self) -> Vec<view::RecentRepo> {
        self.recent
            .iter()
            .map(|path| view::RecentRepo {
                path: path.clone(),
                missing: self.missing.contains(path),
            })
            .collect()
    }

    /// The window gained focus: the tab shown re-reads (the worktree is not watched, an editor may
    /// have changed it). Then every tab gets its tick: only the one shown re-reads now.
    fn auto_refresh(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused);
        if crate::refresh::focus_gained(&mut self.focused, focused) {
            self.tabs[self.active].auto.mark();
        }
        let now = std::time::Instant::now();
        let interval = self.settings.fetch_minutes.duration();
        let app_blocked = self.clone.dialog().is_some() || self.settings_box.open;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let shown = index == self.active;
            if !shown {
                // A content search of a hidden tab is slow work nobody watches.
                tab.stop_search();
            }
            tab.tick(now, shown);
            tab.tick_fetch(now, shown, interval, app_blocked);
        }
        self.tabs[self.active].start_colouring(self.settings.colour_code);
        // The timer of the tab shown ticks even when nothing else repaints the window.
        if let Some(wait) = self.tabs[self.active].fetch_wake(now) {
            ctx.request_repaint_after(wait);
        }
    }

    /// The shortcuts pressed in this frame: none with a menu, a popup or a modal window open
    /// (the keys are theirs), only the global ones while a text field has the keyboard.
    fn shortcuts(&self, ctx: &egui::Context) -> keys::Pressed {
        let popup = egui::Popup::is_any_open(ctx);
        let modal = self.clone.dialog().is_some()
            || self.settings_box.open
            || self.help.is_some()
            || self.path_dialog.is_some()
            || self.credentials.open().is_some()
            || self.tabs[self.active]
                .repo
                .as_ref()
                .is_some_and(crate::RepoView::modal_open);
        let commands = if popup || modal {
            Vec::new()
        } else {
            keys::take(ctx, keys::typing(ctx))
        };
        keys::Pressed { commands, popup }
    }

    /// The actions of the app's shortcuts: settings, tabs, scale.
    fn app_shortcuts(&self, commands: &[Command]) -> Vec<crate::Action> {
        let change = |change| crate::Action::Settings(settings::Action::Change(change));
        let len = self.tabs.len();
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Settings => Some(crate::Action::Settings(settings::Action::Open)),
                // As File → "Open repository…", which is not there without a folder dialog.
                Command::OpenRepo => self
                    .platform
                    .capabilities()
                    .open_folder
                    .then_some(crate::Action::Tabs(Action::PickFolder)),
                // As the "×" of the tab shown (which does not close while it writes).
                Command::CloseTab => Some(crate::Action::Tabs(Action::CloseTab(self.active))),
                Command::NextTab => Some(crate::Action::Tabs(Action::SwitchTab(
                    (self.active + 1) % len,
                ))),
                Command::PreviousTab => Some(crate::Action::Tabs(Action::SwitchTab(
                    (self.active + len - 1) % len,
                ))),
                Command::ZoomIn => Some(change(Change::Scale(self.settings.scale.larger()))),
                Command::ZoomOut => Some(change(Change::Scale(self.settings.scale.smaller()))),
                Command::ZoomReset => Some(change(Change::Scale(Scale::NORMAL))),
                _ => None,
            })
            .collect()
    }

    fn labels(&self) -> Vec<view::TabLabel> {
        self.tabs
            .iter()
            .map(|tab| view::TabLabel {
                title: tab
                    .path()
                    .map_or_else(|| tr!("tabs-empty"), |p| view::repo_name(p).to_owned()),
                path: tab.path().map(str::to_owned),
                opening: tab.repo.is_none() && tab.requested.is_some(),
                writing: tab.executor.writing().is_some(),
            })
            .collect()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive();
        self.receive_credentials(&ctx);
        self.auto_refresh(&ctx);
        // Before anything is drawn: a menu open now closes on this frame's Esc, which must not
        // reach the tab too (U31).
        let pressed = self.shortcuts(&ctx);
        let capabilities = self.platform.capabilities();
        let can_pick = capabilities.open_folder;
        view::set_can_launch(&ctx, capabilities.external_apps);
        self.check_missing(ctx.input(|i| i.time));
        let recent = self.recent_view();
        // The actions of the menus and of the strip after the tab's: they can change the tab shown.
        let mut strip = Vec::new();
        let bar = view::TitleBar {
            frame: self.frame,
            repo: self.tabs[self.active].repo.as_ref(),
            can_pick,
            can_launch: capabilities.external_apps,
            recent: &recent,
        };
        view::title_bar_panel(ui, &bar, &mut strip);
        // Always shown: after closing the last tab its "+" is still there.
        let labels = self.labels();
        view::tab_strip_panel(ui, &labels, self.active, can_pick, &mut strip);
        strip.extend(self.app_shortcuts(&pressed.commands));
        // Under the tab's own id: panel widths and scroll positions do not pass between tabs.
        let tab = &mut self.tabs[self.active];
        let settings = &self.settings;
        let mut actions = ui
            .push_id(("tab", tab.id), |ui| {
                tab.ui(ui, can_pick, &recent, settings, &pressed)
            })
            .inner;
        if self.settings_box.open {
            // Modal as well: what happened under it is dropped.
            actions.clear();
            strip.clear();
            let pages = view::SettingsPages {
                settings: &self.settings,
                identity: &self.identity,
                writing: self.tabs[self.active].executor.writing().is_some(),
            };
            view::settings_window(&ctx, &self.settings_box, &pages, &mut actions);
        } else if let Some(dialog) = self.clone.dialog() {
            // The dialog is modal: the clicks under it are blocked, the tab's keys are dropped.
            actions.clear();
            strip.clear();
            let progress = self
                .clone
                .running()
                .zip(self.cloning.as_ref())
                .and_then(|(running, tab)| tab.executor.progress(running.ticket));
            view::clone_dialog(&ctx, dialog, progress.as_ref(), can_pick, &mut actions);
        } else if let Some(help) = self.help {
            // Modal as the other two.
            actions.clear();
            strip.clear();
            view::help_dialog(&ctx, help, &mut actions);
        } else if let Some(dialog) = &self.path_dialog {
            // Modal as the others.
            actions.clear();
            strip.clear();
            view::open_path_dialog(&ctx, dialog, &mut actions);
        }
        if let Some(prompt) = self.credentials.open_mut() {
            // Over everything, the tab's dialogs and clone included: what happened under it is
            // dropped.
            actions.clear();
            strip.clear();
            view::credential_dialog(&ctx, prompt, &mut actions);
        }
        for action in actions.into_iter().chain(strip) {
            self.apply(&ctx, action);
        }
        self.follow_identity();
        self.tabs[self.active].after_actions(&ctx);
        view::window_edges(&ctx, self.frame);
        self.persist(frame.storage_mut());
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        view::end_window_move(ctx, raw_input);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.saved = self.state();
        eframe::set_value(storage, KEY, &self.saved);
        eframe::set_value(storage, settings::KEY, &self.settings);
        self.settings_saved = Some(self.settings.clone());
    }
}

/// Drops the egui state of the credential field: its undo history holds copies of the text.
fn forget_field(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(view::credential_field_id()));
}

/// The folder a new clone is proposed to go into: the one that holds the last repo opened or
/// cloned (`recent`, most recent first), so the clones stay together; without one, `home`.
fn clone_base(recent: &[String], home: Option<PathBuf>) -> Option<String> {
    let beside = recent
        .first()
        .and_then(|repo| Path::new(repo).parent())
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf);
    Some(beside.or(home)?.to_string_lossy().into_owned())
}

/// `path` at the top of the recent list, without duplicates and at most [`MAX_RECENT`].
fn remember(recent: &mut Vec<String>, path: &str) {
    recent.retain(|p| p != path);
    recent.insert(0, path.to_owned());
    recent.truncate(MAX_RECENT);
}

/// The recent repos for which `is_dir` says the folder no longer exists.
fn missing(recent: &[String], is_dir: impl Fn(&str) -> bool) -> HashSet<String> {
    recent.iter().filter(|p| !is_dir(p)).cloned().collect()
}

/// Drops the `missing` repos from `recent`, keeping the order of the others.
fn prune(recent: &mut Vec<String>, missing: &HashSet<String>) {
    recent.retain(|p| !missing.contains(p));
}

/// The tab shown after closing `closed`, with `len` tabs left (at least one): the same one if it
/// was another, otherwise the one that took its place or the last.
fn after_close(active: usize, closed: usize, len: usize) -> usize {
    if active > closed {
        active - 1
    } else {
        active.min(len - 1)
    }
}

/// The absolute path of `file` of the worktree at `root`; a non-UTF-8 path (the menus turn it
/// off) is an error.
fn absolute_file(root: &Path, file: &RepoPath) -> std::io::Result<PathBuf> {
    let Some(relative) = file.to_str() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{file}: the path is not UTF-8"),
        ));
    };
    std::path::absolute(root.join(relative))
}

/// Marks the folder dialog closed when dropped.
struct Picking(Arc<AtomicBool>);

impl Drop for Picking {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The check of the recent folders (see [`App::check_missing`]).
#[derive(Default)]
struct MissingCheck {
    /// A check is running: the next one waits for it.
    running: Arc<AtomicBool>,
    /// The answer of the last check, until the UI takes it.
    found: Arc<Mutex<Option<HashSet<String>>>>,
}

/// Marks the check of the recent folders finished when dropped.
struct Checking(Arc<AtomicBool>);

impl Drop for Checking {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Another tab with the same repo as tab `index`.
fn twin(paths: &[Option<&str>], index: usize) -> Option<usize> {
    let path = paths.get(index).copied().flatten()?;
    (0..paths.len()).find(|&other| other != index && paths[other] == Some(path))
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod view_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clone::Kind;
    use project_engine::{Capabilities, MemoryBackend, MemoryOpener};

    /// The job runs inside `spawn`, on the same thread.
    struct Inline;

    impl Platform for Inline {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn pick_folder(&self, on_done: OnPicked) {
            on_done(Ok(None));
        }
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            job();
        }
    }

    use project_engine::OnPicked;

    /// Keeps the dialog "open": the callbacks wait in `pending` until the test calls them.
    #[derive(Default)]
    struct Deferred {
        pending: Mutex<Vec<OnPicked>>,
    }

    impl Platform for Deferred {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                open_folder: true,
                ..Capabilities::default()
            }
        }
        fn pick_folder(&self, on_done: OnPicked) {
            self.pending.lock().unwrap().push(on_done);
        }
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            job();
        }
    }

    #[test]
    fn only_one_folder_dialog_at_a_time() {
        let platform = Arc::new(Deferred::default());
        let mut opener = MemoryOpener::new();
        opener.insert("a", MemoryBackend::sample());
        let mut app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(opener),
            Arc::new(|| {}),
            Saved::default(),
            None,
        );
        let ctx = egui::Context::default();
        app.apply(&ctx, crate::Action::Tabs(Action::PickFolder));
        app.apply(&ctx, crate::Action::Tabs(Action::PickFolder));
        let first = platform.pending.lock().unwrap().pop().unwrap();
        assert!(platform.pending.lock().unwrap().is_empty());
        // Cancelled: the next click opens a dialog again.
        first(Ok(None));
        app.apply(&ctx, crate::Action::Tabs(Action::PickFolder));
        let second = platform.pending.lock().unwrap().pop().unwrap();
        second(Ok(Some("a".to_owned())));
        app.receive();
        assert_eq!(paths(&app), [Some("a")]);
    }

    /// U66: a system dialog that cannot be shown used to look like one closed by the user.
    #[test]
    fn a_folder_dialog_that_cannot_open_says_so_and_asks_for_the_path() {
        let platform = Arc::new(Deferred::default());
        let mut opener = MemoryOpener::new();
        opener.insert("a", MemoryBackend::sample());
        let mut app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(opener),
            Arc::new(|| {}),
            Saved::default(),
            None,
        );
        let ctx = egui::Context::default();
        let pick = |app: &mut App, action: crate::Action, answer: project_engine::Picked| {
            app.apply(&ctx, action);
            let on_done = platform.pending.lock().unwrap().pop().unwrap();
            on_done(answer);
            app.receive();
        };
        let open = || crate::Action::Tabs(Action::PickFolder);
        // Closed by the user: nothing to say.
        pick(&mut app, open(), Ok(None));
        assert_eq!(app.path_dialog, None);
        assert_eq!(app.tabs[0].error, "");
        // Not shown: the status bar says what is missing, and the path can be typed.
        let needs = vec!["xdg-desktop-portal".to_owned(), "zenity".to_owned()];
        pick(&mut app, open(), Err(NoDialog { needs }));
        let error = app.tabs[0].error.clone();
        assert_eq!(
            error,
            "The system's folder dialog did not open: it needs one of xdg-desktop-portal, \
             zenity. Type the path of the folder instead."
        );
        let dialog = app.path_dialog.as_ref().expect("the path dialog");
        assert_eq!(dialog.note.as_deref(), Some(error.as_str()));
        assert_eq!(dialog.target(), None);
        app.apply(
            &ctx,
            crate::Action::Tabs(Action::PathText("  a ".to_owned())),
        );
        let target = app.path_dialog.as_ref().and_then(PathDialog::target);
        assert_eq!(target, Some("a"));
        app.apply(&ctx, crate::Action::Tabs(Action::Open("a".to_owned())));
        // The repo opens and reads itself: every answer in.
        for _ in 0..4 {
            app.receive();
        }
        assert_eq!(app.path_dialog, None);
        assert_eq!(paths(&app), [Some("a")]);
        // "Browse…" of a dialog has its own field: only the message.
        app.apply(&ctx, crate::Action::Clone(clone::Action::Open(Kind::Clone)));
        let browse = crate::Action::Clone(clone::Action::Browse);
        pick(&mut app, browse, Err(NoDialog::default()));
        assert_eq!(app.path_dialog, None);
        assert_eq!(
            app.tabs[app.active].error,
            "The system's folder dialog did not open. Type the path of the folder instead."
        );
        // From the File menu the dialog opens without a note, and "Cancel" closes it.
        app.apply(&ctx, crate::Action::Clone(clone::Action::Close));
        app.apply(&ctx, crate::Action::Tabs(Action::OpenByPath));
        assert_eq!(app.path_dialog, Some(PathDialog::default()));
        app.apply(&ctx, crate::Action::Tabs(Action::ClosePath));
        assert_eq!(app.path_dialog, None);
    }

    /// Keeps the jobs until the test runs or drops them.
    #[derive(Default)]
    struct Held {
        jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    }

    impl Platform for Held {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn pick_folder(&self, on_done: OnPicked) {
            on_done(Ok(None));
        }
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            self.jobs.lock().unwrap().push(job);
        }
    }

    #[test]
    fn the_recent_folders_are_checked_off_the_ui_thread_one_check_at_a_time() {
        let platform = Arc::new(Held::default());
        let saved = Saved {
            recent: vec!["/no/such/folder".to_owned()],
            ..Saved::default()
        };
        let mut app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(MemoryOpener::new()),
            Arc::new(|| {}),
            saved,
            None,
        );
        let held = |platform: &Held| platform.jobs.lock().unwrap().len();
        // The check waits in its job: the frame goes on without an answer.
        app.check_missing(10.0);
        assert_eq!(held(&platform), 1);
        assert!(app.missing.is_empty());
        // A folder that does not answer: no second check piles up behind the first.
        app.check_missing(20.0);
        assert_eq!(held(&platform), 1);
        let job = platform.jobs.lock().unwrap().pop().unwrap();
        job();
        // The answer is taken on the next frame; the check was due long ago, so it starts again.
        app.check_missing(20.1);
        assert!(app.missing.contains("/no/such/folder"));
        assert_eq!(held(&platform), 1);
        let job = platform.jobs.lock().unwrap().pop().unwrap();
        job();
        app.check_missing(20.5);
        assert_eq!(held(&platform), 0, "checked less than a second ago");
        // A job the platform drops without running does not stop the next checks.
        app.check_missing(30.0);
        assert_eq!(held(&platform), 1);
        platform.jobs.lock().unwrap().clear();
        app.check_missing(40.0);
        assert_eq!(held(&platform), 1);
    }

    /// An app with repos `a` and `b`, restored from `saved`, after the answers arrived.
    fn app(saved: Saved, repo: Option<&str>) -> App {
        let mut opener = MemoryOpener::new();
        opener.insert("a", MemoryBackend::sample());
        opener.insert("b", MemoryBackend::sample());
        let mut app = App::restore(
            Arc::new(Inline),
            Arc::new(opener),
            Arc::new(|| {}),
            saved,
            repo.map(str::to_owned),
        );
        app.receive();
        app
    }

    fn paths(app: &App) -> Vec<Option<&str>> {
        app.tabs.iter().map(|t| t.path()).collect()
    }

    /// U67: a repo with uncommitted changes opens on them, a clean one on HEAD's commit; only
    /// the first status of the tab chooses, a refresh leaves the selection where it is.
    #[test]
    fn the_first_selection_is_the_changes_when_there_are_some() {
        let selection = |app: &App| {
            let repo = app.tabs[app.active].repo.as_ref().expect("open repo");
            let commit = repo.list.selected_commit().map(|c| c.id);
            (repo.worktree_selected, commit)
        };
        let ctx = egui::Context::default();
        let head = project_engine::GitRead::head(&MemoryBackend::sample())
            .unwrap()
            .target();
        let mut app = app(Saved::default(), Some("a"));
        // The repo is open: now the answers of what it asked on opening.
        app.receive();
        assert_eq!(
            selection(&app),
            (true, head),
            "the changes, HEAD under them"
        );
        // A commit chosen by hand, then a refresh and a new status: it stays.
        app.apply(&ctx, crate::Action::Select(2));
        let chosen = selection(&app);
        assert!(!chosen.0 && chosen.1.is_some() && chosen.1 != head);
        app.apply(&ctx, crate::Action::Refresh);
        app.receive();
        assert_eq!(selection(&app), chosen, "not on refresh");

        let mut clean = MemoryBackend::sample();
        clean.set_entries(Vec::new());
        let mut opener = MemoryOpener::new();
        opener.insert("clean", clean);
        let mut app = App::restore(
            Arc::new(Inline),
            Arc::new(opener),
            Arc::new(|| {}),
            Saved::default(),
            Some("clean".to_owned()),
        );
        app.receive();
        app.receive();
        assert_eq!(selection(&app), (false, head), "nothing to commit: HEAD");
    }

    /// U67: a clone is proposed beside the last repo opened, or in the home folder.
    #[test]
    fn a_clone_is_proposed_beside_the_last_repo_or_at_home() {
        let home = || Some(PathBuf::from("/home/me"));
        let recent = ["/work/app".to_owned(), "/old/site".to_owned()];
        assert_eq!(clone_base(&recent, home()).as_deref(), Some("/work"));
        assert_eq!(clone_base(&[], home()).as_deref(), Some("/home/me"));
        // A recent repo without a parent (a relative name, the root): home.
        assert_eq!(
            clone_base(&["repo".to_owned()], home()).as_deref(),
            Some("/home/me")
        );
        assert_eq!(
            clone_base(&["/".to_owned()], home()).as_deref(),
            Some("/home/me")
        );
        assert_eq!(clone_base(&[], None), None);
    }

    #[test]
    fn recent_is_deduplicated_and_capped() {
        let mut recent = Vec::new();
        for n in 0..12 {
            remember(&mut recent, &format!("r{n}"));
        }
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!(recent[0], "r11");
        remember(&mut recent, "r5");
        assert_eq!(recent[0], "r5");
        assert_eq!(recent.iter().filter(|p| *p == "r5").count(), 1);
        assert_eq!(recent.len(), MAX_RECENT);
    }

    #[test]
    fn missing_folders_are_found_and_pruned_in_order() {
        let mut recent: Vec<String> = ["/a", "/gone", "/b", "/gone2"].map(String::from).into();
        let gone = missing(&recent, |p| !p.starts_with("/gone"));
        assert_eq!(gone, HashSet::from(["/gone".into(), "/gone2".into()]));
        prune(&mut recent, &gone);
        assert_eq!(recent, ["/a", "/b"]);
        prune(&mut recent, &HashSet::new());
        assert_eq!(recent, ["/a", "/b"]);
    }

    #[test]
    fn forget_missing_drops_them_and_checks_at_most_every_second() {
        let saved = Saved {
            recent: vec!["/surely/not/a/folder".into(), ".".into()],
            ..Saved::default()
        };
        let mut app = app(saved, None);
        app.check_missing(10.0);
        assert!(app.recent_view()[0].missing);
        assert!(!app.recent_view()[1].missing);
        // Within the second: not checked again.
        app.recent.push("/another/missing".into());
        app.check_missing(10.5);
        assert!(!app.missing.contains("/another/missing"));
        app.check_missing(11.0);
        assert!(app.missing.contains("/another/missing"));
        app.apply(
            &egui::Context::default(),
            crate::Action::Tabs(Action::ForgetMissing),
        );
        assert_eq!(app.recent, ["."]);
        assert_eq!(app.state().recent, ["."]);
    }

    #[test]
    fn opening_a_vanished_recent_repo_drops_it() {
        let saved = Saved {
            recent: vec!["a".into(), "gone".into()],
            ..Saved::default()
        };
        let mut app = app(saved, None);
        app.open("gone".into());
        app.receive();
        assert_eq!(app.recent, ["a"]);
    }

    #[test]
    fn tab_ids_are_stable_and_never_reused() {
        let mut app = app(Saved::default(), Some("a"));
        app.open("b".into());
        app.receive();
        let ids: Vec<_> = app.tabs.iter().map(|t| t.id).collect();
        assert_eq!(ids, [0, 1]);
        // Closing the first: the second keeps its id (not its index).
        app.close(0);
        assert_eq!(app.tabs[0].id, 1);
        app.open("a".into());
        app.receive();
        assert_eq!(app.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2]);
        // Closing the last one: the new empty tab gets a new id too.
        app.close(1);
        app.close(0);
        assert_eq!(app.tabs[0].id, 3);
    }

    #[test]
    fn active_tab_after_close() {
        // Closing a tab before the one shown: the same tab, one place to the left.
        assert_eq!(after_close(2, 0, 2), 1);
        // Closing one after: unchanged.
        assert_eq!(after_close(0, 1, 2), 0);
        // Closing the one shown: the one that took its place, or the last.
        assert_eq!(after_close(1, 1, 2), 1);
        assert_eq!(after_close(2, 2, 2), 1);
        assert_eq!(after_close(0, 0, 1), 0);
    }

    #[test]
    fn twin_finds_the_same_repo_in_another_tab() {
        let paths = [Some("a"), None, Some("b"), Some("a")];
        assert_eq!(twin(&paths, 3), Some(0));
        assert_eq!(twin(&paths, 0), Some(3));
        assert_eq!(twin(&paths, 2), None);
        assert_eq!(twin(&paths, 1), None);
    }

    #[test]
    fn saved_state_round_trips_and_tolerates_missing_fields() {
        let saved = Saved {
            tabs: vec!["/a".into(), "/b".into()],
            active: 1,
            recent: vec!["/b".into(), "/a".into(), "/c".into()],
        };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Saved>(&text).unwrap(), saved);
        let old: Saved = serde_json::from_str(r#"{"tabs":["/a"]}"#).unwrap();
        assert_eq!(old.tabs, ["/a"]);
        assert_eq!((old.active, old.recent.len()), (0, 0));
    }

    #[test]
    fn opening_fills_the_empty_tab_then_adds_tabs_and_reuses_open_ones() {
        let mut app = app(Saved::default(), None);
        assert_eq!(paths(&app), [None]);
        app.open("a".into());
        app.receive();
        assert_eq!(paths(&app), [Some("a")]);
        app.open("b".into());
        app.receive();
        assert_eq!((paths(&app), app.active), (vec![Some("a"), Some("b")], 1));
        // Already open: only shown.
        app.open("a".into());
        app.receive();
        assert_eq!((app.tabs.len(), app.active), (2, 0));
        assert_eq!(app.recent, ["b", "a"]);
    }

    #[test]
    fn failed_open_stays_out_of_recent_and_saved_tabs() {
        let mut app = app(Saved::default(), Some("a"));
        app.open("missing".into());
        app.receive();
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tabs[1].repo.is_none());
        assert!(!app.tabs[1].error.is_empty());
        assert_eq!(app.recent, ["a"]);
        assert_eq!(app.state().tabs, ["a"]);
        // The failed tab is empty: the next repo opens there.
        app.open("b".into());
        app.receive();
        assert_eq!(paths(&app), [Some("a"), Some("b")]);
    }

    #[test]
    fn saved_tabs_reopen_and_the_argument_shows_its_tab() {
        let saved = Saved {
            tabs: vec!["a".into(), "b".into()],
            active: 1,
            recent: vec!["b".into(), "a".into()],
        };
        let app_ = app(saved.clone(), None);
        assert_eq!(paths(&app_), [Some("a"), Some("b")]);
        assert_eq!(app_.state(), saved);
        // The argument already among the tabs: shown, not duplicated.
        let app_ = app(saved, Some("a"));
        assert_eq!((app_.tabs.len(), app_.active), (2, 0));
    }

    #[test]
    fn closing_keeps_one_tab_and_persists_only_on_change() {
        let mut app = app(Saved::default(), Some("a"));
        app.open("b".into());
        app.receive();
        app.close(1);
        assert_eq!((paths(&app), app.active), (vec![Some("a")], 0));
        app.close(0);
        assert_eq!(paths(&app), [None]);
        let mut storage = Memory::default();
        app.persist(Some(&mut storage));
        assert_eq!(storage.flushes, 1);
        app.persist(Some(&mut storage));
        assert_eq!(storage.flushes, 1, "unchanged state: not written again");
        let saved: Saved = eframe::get_value(&storage, KEY).unwrap();
        assert_eq!(
            (saved.tabs.len(), saved.recent),
            (0, vec!["b".into(), "a".into()])
        );
    }

    #[test]
    fn settings_are_written_under_their_key_only_when_they_change() {
        use crate::settings::{Change, Theme};
        let mut app = app(Saved::default(), None);
        let ctx = egui::Context::default();
        let mut storage = Memory::default();
        app.persist(Some(&mut storage));
        assert_eq!(storage.flushes, 0, "nothing changed");
        app.apply(
            &ctx,
            crate::Action::Settings(settings::Action::Change(Change::Theme(Theme::Dark))),
        );
        app.apply(
            &ctx,
            crate::Action::Settings(settings::Action::Change(Change::DiffSplit(true))),
        );
        assert_eq!(
            ctx.options(|o| o.theme_preference),
            egui::ThemePreference::Dark
        );
        app.persist(Some(&mut storage));
        assert_eq!(storage.flushes, 1);
        app.persist(Some(&mut storage));
        assert_eq!(storage.flushes, 1, "unchanged settings: not written again");
        assert!(storage.values.contains_key(settings::KEY));
        // Round trip through the storage.
        let loaded = Settings::load(Some(&storage), &egui::Context::default());
        assert_eq!(loaded, app.settings);
        assert_eq!((loaded.theme, loaded.diff_split), (Theme::Dark, true));
    }

    #[test]
    fn the_zoom_keys_change_the_scale_setting_and_it_is_saved() {
        let mut app = app(Saved::default(), None);
        let ctx = egui::Context::default();
        let press = |app: &mut App, command| {
            for action in app.app_shortcuts(&[command]) {
                app.apply(&ctx, action);
            }
        };
        press(&mut app, Command::ZoomIn);
        press(&mut app, Command::ZoomIn);
        assert_eq!(app.settings.scale.percent(), 120);
        assert!(
            !ctx.options(|o| o.zoom_with_keyboard),
            "egui's own keys are off"
        );
        press(&mut app, Command::ZoomOut);
        assert_eq!(app.settings.scale.percent(), 110);
        app.apply(
            &ctx,
            crate::Action::Settings(settings::Action::Change(Change::Dates(
                settings::DateFormat::Relative,
            ))),
        );
        let mut storage = Memory::default();
        app.persist(Some(&mut storage));
        let loaded = Settings::load(Some(&storage), &egui::Context::default());
        assert_eq!(
            (loaded.scale.percent(), loaded.dates),
            (110, settings::DateFormat::Relative)
        );
        press(&mut app, Command::ZoomReset);
        assert_eq!(app.settings.scale, Scale::NORMAL);
    }

    #[test]
    fn ctrl_w_closes_the_tab_shown_and_ctrl_o_asks_for_a_folder() {
        let saved = Saved {
            tabs: vec!["a".into(), "b".into()],
            active: 1,
            recent: Vec::new(),
        };
        let mut app = app(saved, None);
        let ctx = egui::Context::default();
        for action in app.app_shortcuts(&[Command::CloseTab]) {
            app.apply(&ctx, action);
        }
        assert_eq!(paths(&app), [Some("a")]);
        // Without a folder dialog (as File → "Open repository…", which is not there) nothing.
        assert!(app.app_shortcuts(&[Command::OpenRepo]).is_empty());
        let platform = Arc::new(Deferred::default());
        let app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(MemoryOpener::new()),
            Arc::new(|| {}),
            Saved::default(),
            None,
        );
        assert!(matches!(
            app.app_shortcuts(&[Command::OpenRepo]).as_slice(),
            [crate::Action::Tabs(Action::PickFolder)]
        ));
    }

    #[test]
    fn ctrl_tab_goes_around_the_tabs() {
        let saved = Saved {
            tabs: vec!["a".into(), "b".into()],
            active: 1,
            recent: Vec::new(),
        };
        let mut app = app(saved, None);
        let ctx = egui::Context::default();
        for action in app.app_shortcuts(&[Command::NextTab]) {
            app.apply(&ctx, action);
        }
        assert_eq!(app.active, 0);
        for action in app.app_shortcuts(&[Command::PreviousTab]) {
            app.apply(&ctx, action);
        }
        assert_eq!(app.active, 1);
    }

    #[test]
    fn an_old_settings_save_without_the_new_fields_loads() {
        use crate::settings::{Language, Theme};
        let mut storage = Memory::default();
        // RON, as eframe writes it, from before the language and the diff layout.
        eframe::Storage::set_string(
            &mut storage,
            settings::KEY,
            r#"(theme:"light",unknown:3)"#.to_owned(),
        );
        let loaded = Settings::load(Some(&storage), &egui::Context::default());
        assert_eq!(
            (loaded.theme, loaded.language, loaded.diff_split),
            (Theme::Light, Language::System, false)
        );
    }

    /// Keeps the spawned jobs until the test runs them (a clone still in progress).
    #[derive(Default)]
    struct Queued {
        jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    }

    impl Platform for Queued {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                open_folder: true,
                ..Capabilities::default()
            }
        }
        fn pick_folder(&self, on_done: OnPicked) {
            on_done(Ok(Some("/work".to_owned())));
        }
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            self.jobs.lock().unwrap().push(job);
        }
    }

    impl Queued {
        fn run_all(&self) {
            loop {
                let jobs = std::mem::take(&mut *self.jobs.lock().unwrap());
                if jobs.is_empty() {
                    break;
                }
                jobs.into_iter().for_each(|job| job());
            }
        }
    }

    fn clone_fields(url: &str, path: &str) -> crate::Action {
        crate::Action::Clone(clone::Action::Fields(clone::Fields {
            url: url.into(),
            path: path.into(),
            ..Default::default()
        }))
    }

    #[test]
    fn a_clone_opens_in_the_empty_tab_then_in_new_tabs_and_enters_recent() {
        let ctx = egui::Context::default();
        let mut app = app(Saved::default(), None);
        app.apply(&ctx, crate::Action::Clone(clone::Action::Open(Kind::Clone)));
        app.apply(&ctx, clone_fields("a", "copy"));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Submit));
        app.receive();
        assert!(app.clone.dialog().is_none());
        assert_eq!(paths(&app), [Some("copy")]);
        assert_eq!(app.recent, ["copy"]);
        assert!(
            !app.tabs[0].repo.as_ref().unwrap().list.commits().is_empty(),
            "log read"
        );
        // With a repo shown: a new tab, shown.
        app.apply(&ctx, crate::Action::Clone(clone::Action::Open(Kind::Init)));
        app.apply(&ctx, clone_fields("", "fresh"));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Submit));
        app.receive();
        assert_eq!(
            (paths(&app), app.active),
            (vec![Some("copy"), Some("fresh")], 1)
        );
        assert_eq!(app.recent, ["fresh", "copy"]);
        assert_eq!(app.state().tabs, ["copy", "fresh"]);
    }

    #[test]
    fn a_failed_clone_leaves_the_tabs_alone_and_the_dialog_open() {
        let ctx = egui::Context::default();
        let mut app = app(Saved::default(), Some("a"));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Open(Kind::Clone)));
        app.apply(&ctx, clone_fields("nowhere", "copy"));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Submit));
        app.receive();
        assert_eq!(paths(&app), [Some("a")]);
        assert!(app.cloning.is_none());
        let dialog = app.clone.dialog().unwrap();
        assert!(dialog.failure.is_some() && dialog.can_submit());
        assert_eq!(app.recent, ["a"]);
    }

    #[test]
    fn a_clone_in_progress_shows_no_tab_and_can_be_cancelled() {
        let platform = Arc::new(Queued::default());
        let mut opener = MemoryOpener::new();
        opener.insert("a", MemoryBackend::sample());
        let mut app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(opener),
            Arc::new(|| {}),
            Saved::default(),
            None,
        );
        let ctx = egui::Context::default();
        app.apply(&ctx, crate::Action::Clone(clone::Action::Open(Kind::Clone)));
        app.apply(&ctx, clone_fields("https://host/a.git", ""));
        // "Browse…": the destination is the chosen folder plus the name.
        app.apply(&ctx, crate::Action::Clone(clone::Action::Browse));
        app.receive();
        let path = app.clone.dialog().unwrap().fields.path.clone();
        assert_eq!(path, Path::new("/work").join("a").to_string_lossy());
        app.apply(&ctx, clone_fields("a", "copy"));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Submit));
        app.receive();
        assert!(app.clone.running().is_some());
        assert_eq!(paths(&app), [None], "not among the tabs yet");
        // Not closed while running; a second submit does nothing.
        app.apply(&ctx, crate::Action::Clone(clone::Action::Close));
        app.apply(&ctx, crate::Action::Clone(clone::Action::Submit));
        assert!(app.clone.dialog().is_some());
        app.apply(&ctx, crate::Action::Clone(clone::Action::Cancel));
        platform.run_all();
        app.receive();
        let dialog = app.clone.dialog().unwrap();
        assert!(dialog.cancelled && dialog.running.is_none());
        assert!(app.cloning.is_none());
        assert_eq!(paths(&app), [None]);
        assert!(app.recent.is_empty());
    }

    #[derive(Default)]
    struct Memory {
        values: std::collections::HashMap<String, String>,
        flushes: usize,
    }

    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.values.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.values.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.values.remove(key);
        }
        fn flush(&mut self) {
            self.flushes += 1;
        }
    }

    /// Records the programs the app asks to start; `fail`: they do not start.
    #[derive(Default)]
    struct Launcher {
        calls: Mutex<Vec<(&'static str, PathBuf, String)>>,
        fail: AtomicBool,
    }

    impl Launcher {
        fn result(&self) -> std::io::Result<()> {
            if self.fail.load(Ordering::Relaxed) {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no editor",
                ))
            } else {
                Ok(())
            }
        }
    }

    impl Platform for Launcher {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                external_apps: true,
                ..Capabilities::default()
            }
        }
        fn pick_folder(&self, on_done: OnPicked) {
            on_done(Ok(None));
        }
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            job();
        }
        fn show_folder(&self, folder: &Path) -> std::io::Result<()> {
            let call = ("folder", folder.to_path_buf(), String::new());
            self.calls.lock().unwrap().push(call);
            self.result()
        }
        fn open_file(&self, file: &Path, editor: &str) -> std::io::Result<()> {
            let call = ("file", file.to_path_buf(), editor.to_owned());
            self.calls.lock().unwrap().push(call);
            self.result()
        }
    }

    #[test]
    fn file_menus_start_the_platform_on_the_absolute_path() {
        let platform = Arc::new(Launcher::default());
        let mut opener = MemoryOpener::new();
        opener.insert("a", MemoryBackend::sample());
        let mut app = App::restore(
            Arc::clone(&platform) as Arc<dyn Platform>,
            Arc::new(opener),
            Arc::new(|| {}),
            Saved::default(),
            Some("a".to_owned()),
        );
        app.receive();
        let ctx = egui::Context::default();
        let editor = "code -g {file}";
        app.apply(
            &ctx,
            crate::Action::Settings(settings::Action::Change(Change::Editor(editor.into()))),
        );
        let file = RepoPath::from("-dash dir/a b.txt");
        app.apply(&ctx, crate::Action::Tabs(Action::OpenFile(file.clone())));
        app.apply(&ctx, crate::Action::Tabs(Action::ShowFileFolder(file)));
        let expected = std::path::absolute(Path::new("a").join("-dash dir/a b.txt")).unwrap();
        assert!(expected.is_absolute());
        let calls = std::mem::take(&mut *platform.calls.lock().unwrap());
        assert_eq!(
            calls,
            [
                ("file", expected.clone(), editor.to_owned()),
                (
                    "folder",
                    expected.parent().unwrap().to_path_buf(),
                    String::new()
                ),
            ]
        );
        assert!(app.tabs[0].error.is_empty());

        // A program that does not start: its error in the status bar.
        platform.fail.store(true, Ordering::Relaxed);
        app.apply(&ctx, crate::Action::Tabs(Action::OpenFile("x".into())));
        assert!(
            app.tabs[0].error.contains("no editor"),
            "{}",
            app.tabs[0].error
        );

        // A non-UTF-8 path never reaches the platform.
        let bytes = RepoPath::from_bytes(vec![b'f', 0xff]);
        platform.calls.lock().unwrap().clear();
        app.apply(&ctx, crate::Action::Tabs(Action::OpenFile(bytes)));
        assert!(platform.calls.lock().unwrap().is_empty());
        assert!(app.tabs[0].error.contains("UTF-8"));
    }
}
