use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_storage::{ConnectionListState, SavedConnection};

use super::session_page::SessionPage;
use super::session_window_input::SessionWindowInput;
use super::{SessionWindow, WindowState};
use crate::application::WindowLaunch;
use crate::runtime::DeliverInput;
use crate::services::setup_guide::{SetupEnding, SetupGate, should_show};
use crate::ui::setup_guide::{SetupGuide, SetupGuideInit};

impl SessionWindow {
    // The gate's launch rows, read once the first picker window's library has an answer (core ADR 0057).
    pub(super) fn offer_setup_guide(&self) {
        let Some(state) = self.state().filter(|state| state.offer_guide.get()) else {
            return;
        };
        let list = state.services.saved_connections.state();
        if matches!(list, ConnectionListState::Loading) {
            return;
        }
        state.offer_guide.set(false);
        let gate = SetupGate {
            opened_from_menu: false,
            library_ready: matches!(list, ConnectionListState::Ready(_)),
            connections: state.services.saved_connections.connections().len(),
            seen: state.services.settings.setup_guide_seen(),
            first_picker_window: true,
        };
        if self.page() == SessionPage::Picker && should_show(&gate) {
            self.show_setup_guide();
        }
    }

    // The menu's Setup Guide opens over the picker, or in a window of its own beside a busy one.
    pub(super) fn open_setup_guide(&self) {
        match self.page() {
            SessionPage::Picker => self.show_setup_guide(),
            SessionPage::Setup => {}
            SessionPage::Connecting(_) | SessionPage::Failed | SessionPage::Shell => {
                let opened = self
                    .application()
                    .and_downcast::<crate::application::TableProApplication>()
                    .and_then(|app| app.open_window(WindowLaunch::Setup));
                if opened.is_none() {
                    tracing::warn!("no window opened for the setup guide");
                }
            }
        }
    }

    pub(super) fn show_setup_guide(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        if state.setup.borrow().is_some() {
            return;
        }
        let services = &state.services;
        let (importing, filing, finishing) = (self.downgrade(), self.downgrade(), self.downgrade());
        let guide = SetupGuide::new(SetupGuideInit {
            dirs: tablepro_linux_platform::foreign_app_dirs(),
            drivers: services.drivers.clone(),
            connections: services.storage.connections().clone(),
            tasks: services.tasks.clone(),
            settings: services.settings.clone(),
            on_import: Box::new(move |review, plan, done| {
                if let Some(window) = importing.upgrade() {
                    window.import_from_app(
                        review,
                        plan,
                        Box::new(move |written: Vec<SavedConnection>| {
                            done(written.iter().map(|saved| saved.id).collect());
                        }),
                    );
                }
            }),
            on_import_file: Box::new(move || {
                if let Some(window) = filing.upgrade() {
                    window.end_setup_guide(None);
                    input.deliver(SessionWindowInput::ImportConnections);
                }
            }),
            on_end: Box::new(move |ending| {
                if let Some(window) = finishing.upgrade() {
                    window.end_setup_guide(Some(ending));
                }
            }),
        });
        state.setup.replace(Some(guide.clone()));
        self.render();
        guide.start();
    }

    // Finish and Skip run the guide's ending; the file import has its own way on.
    fn end_setup_guide(&self, ending: Option<SetupEnding>) {
        let Some(state) = self.state() else {
            return;
        };
        let Some(guide) = state.setup.take() else {
            return;
        };
        guide.shutdown();
        mark_setup_guide_seen(state);
        self.render();
        match ending {
            Some(SetupEnding::NewConnection) => self.send(SessionWindowInput::OpenConnectDialog),
            Some(SetupEnding::Sample) => self.open_sample(),
            Some(SetupEnding::Open(id)) => self.open_stored(id),
            Some(SetupEnding::Select(ids)) => self.focus_connections(&ids),
            Some(SetupEnding::Stay) | None => {}
        }
    }

    // Leaving the page by another route, such as a connect from the menu, ends the guide with nothing run.
    pub(super) fn leave_setup_guide(&self) {
        let Some(state) = self.state() else {
            return;
        };
        let Some(guide) = state.setup.try_borrow_mut().ok().and_then(|mut setup| setup.take()) else {
            return;
        };
        guide.shutdown();
        mark_setup_guide_seen(state);
    }

    fn open_sample(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let data = state.services.storage.paths().data.clone();
        let store = state.services.storage.connections().clone();
        let name = crate::i18n::gettext("Chinook (Sample)");
        let blocking = state.services.tasks.clone();
        crate::runtime::spawn_held(&state.services.tasks, &*state.services.hold(), async move {
            let made = blocking
                .spawn_blocking_task(move || crate::services::sample_database::ensure_blocking(&data, &store, &name))
                .await;
            let failure = match made {
                Ok(Ok(saved)) => {
                    input.deliver(SessionWindowInput::OpenSaved(Box::new(saved)));
                    return;
                }
                Ok(Err(error)) => error.to_string(),
                Err(failure) => failure.to_string(),
            };
            tracing::warn!(%failure, "the sample database was not set up");
            input.deliver(SessionWindowInput::ShowToast(crate::i18n::gettext(
                "The sample database could not be set up.",
            )));
        });
    }

    // The store's own list, which holds a write at once; the pickers' list follows it a moment later.
    pub(super) fn open_stored(&self, id: uuid::Uuid) {
        let stored = self
            .state()
            .and_then(|state| match state.services.storage.connections().snapshot().state {
                ConnectionListState::Ready(list) => list.connections.iter().find(|saved| saved.id == id).cloned(),
                ConnectionListState::Loading | ConnectionListState::Unavailable(_) => None,
            });
        match stored {
            Some(saved) => self.send(SessionWindowInput::OpenSaved(Box::new(saved))),
            None => tracing::warn!(%id, "an imported connection to open is gone"),
        }
    }

    // Every way an import shows its connections comes here, the picker window an import elsewhere picks included.
    pub(super) fn focus_connections(&self, ids: &[uuid::Uuid]) {
        if let Some(picker) = self.imp().picker.get() {
            picker.end_search();
        }
        if let Some(welcome) = self.imp().welcome.borrow().as_ref() {
            welcome.focus_connections(ids);
        }
    }
}

fn mark_setup_guide_seen(state: &WindowState) {
    if let Err(error) = state.services.settings.set_setup_guide_seen(true) {
        tracing::warn!(%error, "the setup guide was not marked seen");
    }
}
