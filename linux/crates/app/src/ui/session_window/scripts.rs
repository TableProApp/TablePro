use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::DataModel;
use tablepro_session::SessionKey;

use super::session_page::SessionPage;
use super::session_window_input::{ScriptInput, SessionWindowInput, WaitingScript};
use super::{SessionWindow, file_display_name};
use crate::application::WindowLaunch;
use crate::runtime::DeliverInput;
use crate::ui::workspace::{Workspace, WorkspaceInput};

impl SessionWindow {
    // Every window: while a script waited, a tab bound to its file may have come back in another one.
    fn focus_bound_tab(&self, file: &gio::File) -> bool {
        self.application()
            .is_some_and(|app| Self::focus_tab_bound_to(&app, file))
    }

    // A workspace handling input answers no lookup, so the caller checks its own tabs itself.
    pub(crate) fn focus_tab_bound_to(app: &impl IsA<gtk::Application>, file: &gio::File) -> bool {
        let found = app
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<SessionWindow>().ok())
            .find_map(|window| window.script_tab(file).map(|tab| (window, tab)));
        let Some((window, tab)) = found else {
            return false;
        };
        window.send(SessionWindowInput::FocusTab(tab));
        window.present();
        true
    }

    pub(crate) fn script_tab(&self, file: &gio::File) -> Option<uuid::Uuid> {
        self.workspaces()
            .iter()
            .find_map(|workspace| workspace.editor_tab_for(file))
    }

    // Read the way Open SQL File reads, with the same limit and messages.
    pub(super) fn on_script_input(&self, input: ScriptInput) {
        match input {
            ScriptInput::Open(file) => self.on_open_script(file),
            ScriptInput::Loaded { file, text, target } => self.on_script_loaded(file, text, target),
            ScriptInput::Shared { title, sql } => {
                let target = self.relational_front().and_then(|workspace| workspace.key());
                self.place_waiting_script(WaitingScript::Shared { title, sql }, target);
            }
            ScriptInput::For { key, scripts } => self.on_scripts_for(key, scripts),
            ScriptInput::DropWaiting => {
                self.imp().waiting_scripts.borrow_mut().clear();
                self.show_waiting_scripts();
            }
        }
    }

    fn relational_front(&self) -> Option<Workspace> {
        self.workspace()
            .filter(|workspace| workspace.data_model() == Some(DataModel::Relational))
    }

    // The session in front now is the one it goes to, even if another comes forward during a slow read.
    pub(super) fn on_open_script(&self, file: gio::File) {
        let Some(input) = self.input() else {
            return;
        };
        let target = self.relational_front().and_then(|workspace| workspace.key());
        glib::spawn_future_local(async move {
            let text = crate::ui::editor::load_text(&file).await;
            input.deliver(SessionWindowInput::Script(ScriptInput::Loaded { file, text, target }));
        });
    }

    fn on_script_loaded(&self, file: gio::File, text: Result<String, String>, target: Option<SessionKey>) {
        let text = match text {
            Ok(text) => text,
            Err(reason) => {
                let name = file.parse_name().to_string();
                self.show_toast(&crate::i18n::gettext_f(
                    "{file} could not be opened. {reason}",
                    &[("file", &name), ("reason", &reason)],
                ));
                return;
            }
        };
        if self.focus_bound_tab(&file) {
            return;
        }
        self.place_waiting_script(WaitingScript::File { file, text }, target);
    }

    // A script opens in the relational session in front and is never run.
    fn place_waiting_script(&self, script: WaitingScript, target: Option<SessionKey>) {
        let chosen = target.and_then(|key| {
            self.workspaces()
                .into_iter()
                .find(|workspace| workspace.key().as_ref() == Some(&key))
        });
        let front = chosen
            .or_else(|| self.workspace())
            .filter(|workspace| workspace.data_model() == Some(DataModel::Relational))
            .and_then(|workspace| workspace.sender());
        match front {
            Some(input) => input.deliver(script_input(script)),
            None if self.page() != SessionPage::Shell => self.wait_for_session(script),
            None => self.ask_elsewhere(vec![script]),
        }
    }

    fn wait_for_session(&self, script: WaitingScript) {
        {
            let mut waiting = self.imp().waiting_scripts.borrow_mut();
            waiting.retain(|kept| !kept.same_as(&script));
            waiting.push(script);
        }
        self.show_waiting_scripts();
    }

    // A session that holds keys or documents runs no SQL, so the script
    // asks for a connection in a window of its own.
    fn ask_elsewhere(&self, scripts: Vec<WaitingScript>) {
        if scripts.is_empty() {
            return;
        }
        let window = self
            .application()
            .and_downcast::<crate::application::TableProApplication>()
            .and_then(|app| app.open_window(WindowLaunch::Picker))
            .and_downcast::<SessionWindow>();
        let Some(window) = window else {
            tracing::warn!("no window to open a SQL file in");
            return;
        };
        for script in scripts {
            window.send(SessionWindowInput::Script(match script {
                WaitingScript::File { file, text } => ScriptInput::Loaded {
                    file,
                    text: Ok(text),
                    target: None,
                },
                WaitingScript::Shared { title, sql } => ScriptInput::Shared { title, sql },
            }));
        }
    }

    // Only to a session that has joined there: one still connecting could fail or be cancelled, and
    // the scripts would no longer be asked for anywhere.
    pub(super) fn hand_waiting_scripts_to(&self, window_id: u32, key: &SessionKey) {
        let Some(owner) = self
            .application()
            .and_then(|app| app.window_by_id(window_id))
            .and_downcast::<SessionWindow>()
        else {
            return;
        };
        if self.imp().waiting_scripts.borrow().is_empty() {
            return;
        }
        if !owner
            .workspaces()
            .iter()
            .any(|workspace| workspace.key().as_ref() == Some(key))
        {
            self.show_toast(&crate::i18n::gettext(
                "That connection is still connecting in another window. Choose it again once it is open.",
            ));
            return;
        }
        let scripts = self.imp().waiting_scripts.take();
        owner.send(SessionWindowInput::Script(ScriptInput::For {
            key: key.clone(),
            scripts,
        }));
        self.show_waiting_scripts();
    }

    // The session left between the hand-over and now: they wait here instead, behind the picker's banner.
    fn on_scripts_for(&self, key: SessionKey, scripts: Vec<WaitingScript>) {
        match self
            .workspaces()
            .into_iter()
            .find(|workspace| workspace.key().as_ref() == Some(&key))
        {
            Some(workspace) => self.open_scripts_in(&workspace, scripts),
            None => {
                for script in scripts {
                    self.wait_for_session(script);
                }
            }
        }
    }

    // A session that runs no SQL leaves them waiting for one that does.
    pub(super) fn open_scripts_in(&self, workspace: &Workspace, scripts: Vec<WaitingScript>) {
        let scripts: Vec<WaitingScript> = scripts
            .into_iter()
            .filter(|script| !script.file().is_some_and(|file| self.focus_bound_tab(file)))
            .collect();
        let input = workspace
            .sender()
            .filter(|_| workspace.data_model() == Some(DataModel::Relational));
        match input {
            Some(input) => {
                for script in scripts {
                    input.deliver(script_input(script));
                }
            }
            None => self.ask_elsewhere(scripts),
        }
    }

    pub(super) fn show_waiting_scripts(&self) {
        let Some(picker) = self.imp().picker.get() else {
            return;
        };
        let banner = picker.script_banner();
        let title = waiting_title(&self.imp().waiting_scripts.borrow());
        match title {
            Some(title) => {
                banner.set_title(&title);
                banner.set_revealed(true);
            }
            None => banner.set_revealed(false),
        }
    }
}

fn script_input(script: WaitingScript) -> WorkspaceInput {
    match script {
        WaitingScript::File { file, text } => WorkspaceInput::OpenScript { file, text },
        WaitingScript::Shared { sql, .. } => WorkspaceInput::OpenInEditor { sql, database: None },
    }
}

fn waiting_title(waiting: &[WaitingScript]) -> Option<String> {
    match waiting {
        [] => None,
        [WaitingScript::File { file, .. }] => Some(crate::i18n::gettext_f(
            "Choose a connection to open “{name}”",
            &[("name", &file_display_name(&file.uri()))],
        )),
        [WaitingScript::Shared { title, .. }] if !title.trim().is_empty() => Some(crate::i18n::gettext_f(
            "Choose a connection to open “{name}”",
            &[("name", title.trim())],
        )),
        [WaitingScript::Shared { .. }] => Some(crate::i18n::gettext("Choose a connection to open the shared query")),
        waiting if waiting.iter().all(|script| script.file().is_some()) => {
            let count = waiting.len();
            Some(crate::i18n::ngettext_f(
                "Choose a connection to open {n} SQL file",
                "Choose a connection to open {n} SQL files",
                u32::try_from(count).unwrap_or(u32::MAX),
                &[("n", &count.to_string())],
            ))
        }
        waiting => {
            let count = waiting.len();
            Some(crate::i18n::ngettext_f(
                "Choose a connection to open {n} query",
                "Choose a connection to open {n} queries",
                u32::try_from(count).unwrap_or(u32::MAX),
                &[("n", &count.to_string())],
            ))
        }
    }
}
