//! Reopening a session that was open when the application last quit,
//! and keeping the record of open sessions in step with the window.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_session::SessionKey;
use tablepro_storage::SavedConnection;
use uuid::Uuid;

use super::{SessionWindow, SessionWindowInput};
use crate::runtime::DeliverInput;

impl SessionWindow {
    /// A file opens as the file manager would open it. A saved
    /// connection is looked up first, since it may have been deleted
    /// since the quit.
    pub(super) fn on_restore(&self, key: SessionKey) {
        let id = match key {
            SessionKey::File(uri) => {
                self.on_open_file(gio::File::for_uri(&uri));
                return;
            }
            SessionKey::Saved(id) => id,
            SessionKey::SavedIn { id, database } => {
                self.restore_database(id, database);
                return;
            }
        };
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        // The list the window follows has it once read: the keys restored
        // beside the first need no read of the file each.
        if matches!(
            state.services.saved_connections.state(),
            tablepro_storage::ConnectionListState::Ready(_)
        ) {
            let saved = state.services.saved_connections.get(id).map(Box::new);
            input.deliver(SessionWindowInput::RestoreSaved { id, saved });
            return;
        }
        let store = state.services.storage.connections().clone();
        let reading = state.services.tasks.spawn_blocking_task(move || store.load_blocking());
        glib::spawn_future_local(async move {
            match reading.await {
                Ok(Ok(connections)) => {
                    let saved = connections.iter().find(|saved| saved.id == id).cloned().map(Box::new);
                    input.deliver(SessionWindowInput::RestoreSaved { id, saved });
                }
                // The key stays recorded: the list may read again once
                // the user resets it, which the picker's banner offers.
                Ok(Err(error)) => {
                    tracing::warn!(%error, "a session was not restored: the saved connections could not be read");
                    input.deliver(SessionWindowInput::RestoreUnread(SessionKey::Saved(id)));
                }
                Err(failure) => {
                    tracing::warn!(%failure, "a session was not restored: the connections read task failed");
                    input.deliver(SessionWindowInput::RestoreUnread(SessionKey::Saved(id)));
                }
            }
        });
    }

    /// Another database of a connection reopens beside it (0030): with the
    /// connection's restore, which takes it, or beside the connection open
    /// or connecting already. One with no connection to open beside is
    /// forgotten.
    fn restore_database(&self, id: Uuid, database: String) {
        let key = SessionKey::SavedIn {
            id,
            database: database.clone(),
        };
        let connection = SessionKey::Saved(id);
        if self.imp().restoring.borrow().contains(&connection) {
            return;
        }
        self.end_restore(&key);
        if self.held_session(&connection).is_some() {
            self.open_database(id, database);
            return;
        }
        let joined = {
            let mut connects = self.imp().connects.borrow_mut();
            match connects.iter_mut().find(|pending| pending.claim.key() == &connection) {
                Some(pending) => {
                    pending.databases.push(database);
                    true
                }
                None => false,
            }
        };
        if !joined {
            self.forget_session(&key);
        }
    }

    /// The databases restored with the connection `id`, which its restore
    /// takes.
    fn take_restored_databases(&self, id: Uuid) -> Vec<String> {
        let Ok(mut restoring) = self.imp().restoring.try_borrow_mut() else {
            return Vec::new();
        };
        let mut databases = Vec::new();
        restoring.retain(|key| match key {
            SessionKey::SavedIn { id: of, database } if *of == id => {
                databases.push(database.clone());
                false
            }
            _ => true,
        });
        databases
    }

    pub(super) fn on_restore_saved(&self, id: Uuid, saved: Option<SavedConnection>) {
        self.end_restore(&SessionKey::Saved(id));
        let databases = self.take_restored_databases(id);
        // It may have been edited or deleted since the lookup read it.
        match saved.and_then(|saved| self.saved_as_stored(&saved)) {
            Some(saved) => self.connect_saved(saved, databases),
            None => {
                self.forget_session(&SessionKey::Saved(id));
                for database in databases {
                    self.forget_session(&SessionKey::SavedIn { id, database });
                }
                self.show_toast(&crate::i18n::gettext("The connection was deleted."));
            }
        }
    }

    /// Record the session the window adopted when a later launch can
    /// open it again: a file, a connection the saved list holds, or
    /// another database of one, which reopens beside it. One that was
    /// never saved has nothing to reopen it from.
    pub(super) fn remember_session(&self, key: &SessionKey, saved: Option<&SavedConnection>) {
        let restorable = match key {
            SessionKey::File(_) => true,
            SessionKey::Saved(_) => saved.is_some(),
            SessionKey::SavedIn { .. } => true,
        };
        if restorable && let Some(state) = self.state() {
            state.services.open_sessions().add(key.clone(), self.id());
        }
    }

    pub(super) fn forget_session(&self, key: &SessionKey) {
        if let Some(state) = self.state() {
            state.services.open_sessions().remove(key);
        }
    }

    /// The restore has its answer, and what the window does with it
    /// speaks for the key.
    pub(super) fn end_restore(&self, key: &SessionKey) {
        self.imp().restoring.borrow_mut().retain(|restoring| restoring != key);
    }

    /// A window closed before its restore had an answer holds no claim
    /// whose release would forget the keys.
    pub(super) fn abandon_restore(&self) {
        let restoring = match self.imp().restoring.try_borrow_mut() {
            Ok(mut restoring) => std::mem::take(&mut *restoring),
            Err(_) => return,
        };
        for key in restoring {
            self.forget_unclaimed(&key);
        }
    }

    /// Forget a key this window has no claim on, unless another window
    /// shows that session.
    pub(super) fn forget_unclaimed(&self, key: &SessionKey) {
        if let Some(state) = self.state()
            && state.context.sessions.window_for(key).is_none()
        {
            state.services.open_sessions().remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tablepro_session::fakes::{FakeConnector, FakeEstablish};
    use tablepro_session::{PendingSave, SessionKey};
    use tablepro_test_support::ConnectionScript;

    use super::*;
    use crate::application::WindowLaunch;
    use crate::test_support::wait_until;
    use crate::ui::connect_dialog::ConnectSubmission;
    use crate::ui::session_window::tests::{Script, TestWindow, WAIT};
    use crate::workspace::OpenSessionsRecord;

    impl TestWindow {
        fn recorded(&self) -> Vec<SessionKey> {
            self.services.open_sessions().keys()
        }

        /// Open a window on `key` the way a launch restoring it does.
        fn restored_window(&self, key: &SessionKey) -> SessionWindow {
            self.restored_window_of(std::slice::from_ref(key))
        }

        /// Open one window on `keys` the way a launch restoring that
        /// recorded window does.
        fn restored_window_of(&self, keys: &[SessionKey]) -> SessionWindow {
            self.services
                .open_sessions()
                .restore(OpenSessionsRecord::from_windows([keys]));
            let window = self
                .app
                .open_window(WindowLaunch::Restore(keys.to_vec()))
                .and_then(|window| window.downcast::<SessionWindow>().ok())
                .expect("a restored window");
            self.services.open_sessions().assign(keys, window.id());
            window
        }

        /// The URI a file under the test's directory is keyed by.
        fn file_key(&self, name: &str) -> SessionKey {
            let dir = std::fs::canonicalize(self.dir()).expect("the canonical directory");
            let uri = glib::filename_to_uri(dir.join(name), None).expect("a file URI");
            SessionKey::File(uri.to_string())
        }
    }

    fn wait_for(window: &SessionWindow, page: &str) {
        wait_until(WAIT, || window.page_name() == page)
            .unwrap_or_else(|_| panic!("the window stayed on {}, not {page}", window.page_name()));
    }

    fn submission(test: &TestWindow) -> ConnectSubmission {
        let mut connection = test.saved.clone();
        connection.id = Uuid::new_v4();
        connection.name = "Submitted".to_owned();
        ConnectSubmission {
            request: FakeConnector::request().expect("a request"),
            pending_save: PendingSave {
                connection,
                file: None,
                secrets: Vec::new(),
                forget: Vec::new(),
                is_new: true,
            },
        }
    }

    #[gtk4::test]
    fn adoption_adds_persisted_key_only() {
        let test = TestWindow::picker("AdoptPersisted");
        let list = test.services.storage.paths().connections_file();
        // A directory where the list goes makes its write fail.
        std::fs::remove_file(&list).expect("remove the list");
        std::fs::create_dir(&list).expect("block the list");
        let refused = submission(&test);
        let refused_key = SessionKey::Saved(refused.pending_save.connection.id);

        test.window
            .send(SessionWindowInput::ConnectFromDialog(Box::new(refused)));
        test.wait_for_page("connect-failed");
        assert!(
            !test.recorded().contains(&refused_key),
            "a connection whose entry was not saved was recorded"
        );

        std::fs::remove_dir(&list).expect("unblock the list");
        test.window.send(SessionWindowInput::CancelConnect);
        test.wait_for_page("picker");
        let saved = submission(&test);
        let saved_key = SessionKey::Saved(saved.pending_save.connection.id);
        test.window.send(SessionWindowInput::ConnectFromDialog(Box::new(saved)));
        test.wait_for_page("workspace");

        assert_eq!(test.recorded(), [saved_key]);
    }

    #[gtk4::test]
    fn an_opened_file_is_recorded_and_a_disconnect_forgets_it() {
        let test = TestWindow::picker("RecordFile");
        std::fs::write(test.dir().join("local.db"), b"").expect("seed");
        let key = test.file_key("local.db");

        test.window.send(SessionWindowInput::OpenFile(gio::File::for_path(
            test.dir().join("local.db"),
        )));
        test.wait_for_page("workspace");
        assert_eq!(test.recorded(), std::slice::from_ref(&key));

        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        assert!(test.recorded().is_empty(), "a disconnected session stayed recorded");
    }

    #[gtk4::test]
    fn a_closed_window_forgets_its_session() {
        let test = TestWindow::connected("CloseForgets");
        assert_eq!(test.recorded(), [test.key()]);

        test.window.close();

        wait_until(WAIT, || test.recorded().is_empty()).expect("the closed window's session to be forgotten");
    }

    #[gtk4::test]
    fn a_restored_saved_connection_connects_and_stays_recorded() {
        let test = TestWindow::picker("RestoreSaved");

        let window = test.restored_window(&test.key());
        wait_for(&window, "workspace");

        assert_eq!(test.services.sessions.window_for(&test.key()), Some(window.id()));
        assert_eq!(test.recorded(), [test.key()]);
    }

    #[gtk4::test]
    fn cancel_connect_removes_key() {
        let test = TestWindow::with_script(
            "RestoreCancel",
            Script {
                establish: vec![FakeEstablish::Late {
                    after: Duration::from_millis(300),
                    script: ConnectionScript::default(),
                }],
                ..Script::default()
            },
        );
        let window = test.restored_window(&test.key());
        wait_for(&window, "connecting");
        assert_eq!(test.recorded(), [test.key()]);

        window.send(SessionWindowInput::CancelConnect);
        wait_for(&window, "picker");

        assert!(test.recorded().is_empty(), "a cancelled restore stayed recorded");
    }

    #[gtk4::test]
    fn a_deleted_saved_connection_is_forgotten_and_shows_the_picker() {
        let test = TestWindow::picker("RestoreDeleted");
        let gone = SessionKey::Saved(Uuid::new_v4());

        let window = test.restored_window(&gone);
        wait_until(WAIT, || test.recorded().is_empty()).expect("the deleted connection to be forgotten");

        assert_eq!(window.page_name(), "picker");
        assert!(
            test.connector.calls().is_empty(),
            "a deleted connection was connected to"
        );
    }

    #[gtk4::test]
    fn a_restored_window_closed_before_its_lookup_forgets_the_session() {
        let test = TestWindow::picker("RestoreClosedEarly");

        let window = test.restored_window(&test.key());
        window.close();

        assert!(
            test.recorded().is_empty(),
            "the closed window's session stayed recorded"
        );
        let _ = wait_until(Duration::from_millis(300), || {
            test.services.sessions.window_for(&test.key()).is_some()
        });
        assert_eq!(
            test.services.sessions.window_for(&test.key()),
            None,
            "the closed window connected"
        );
    }

    #[gtk4::test]
    fn a_failed_open_of_a_file_another_window_shows_keeps_it_recorded() {
        let test = TestWindow::picker("OpenGoneFile");
        let path = test.dir().join("local.db");
        std::fs::write(&path, b"").expect("seed");
        let key = test.file_key("local.db");
        test.window
            .send(SessionWindowInput::OpenFile(gio::File::for_path(&path)));
        test.wait_for_page("workspace");
        std::fs::remove_file(&path).expect("delete the file");
        let SessionKey::File(uri) = &key else {
            panic!("{key:?} is not a file key");
        };
        test.window.set_visible(false);

        test.app.open_window(WindowLaunch::OpenFile(gio::File::for_uri(uri)));
        wait_until(WAIT, || test.window.is_visible()).expect("the window showing the file to come forward");

        assert_eq!(test.recorded(), [key]);
    }

    /// The keys a window recorded connect at once, so one that fails
    /// first says why in this window and the others still open here.
    #[gtk4::test]
    fn a_restored_window_whose_first_key_fails_opens_the_rest_in_it() {
        let test = TestWindow::picker("RestoreFirstFails");
        let gone = test.file_key("gone.db");

        let window = test.restored_window_of(&[gone, test.key()]);
        wait_for(&window, "workspace");
        crate::test_support::drain_main_context();

        assert_eq!(test.services.sessions.window_for(&test.key()), Some(window.id()));
        assert_eq!(
            test.app.windows().len(),
            2,
            "the restore spilled into a window of its own"
        );
        assert_eq!(window.workspaces().len(), 1);
        assert_eq!(test.recorded(), [test.key()]);
        assert_eq!(test.connector.calls().len(), 1, "the missing file was connected to");
    }

    /// A database open beside its connection reopens beside it; one whose
    /// connection does not reopen is forgotten (0030).
    #[gtk4::test]
    fn a_database_open_beside_its_connection_reopens_with_it() {
        let test = TestWindow::with_script(
            "RestoreDatabase",
            Script {
                network: true,
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        crate::test_support::finish_on_main(WAIT, async move {
            tablepro_core::credentials::SecretVault::store(
                &*vault,
                id,
                tablepro_core::credentials::SecretKind::DatabasePassword,
                &secrecy::SecretString::from("s3cret"),
                "label",
            )
            .await
        })
        .expect("the store to end")
        .expect("the password stored");
        let sibling = SessionKey::SavedIn {
            id,
            database: "analytics".to_owned(),
        };
        let orphan = SessionKey::SavedIn {
            id: Uuid::new_v4(),
            database: "analytics".to_owned(),
        };

        let window = test.restored_window_of(&[test.key(), sibling.clone(), orphan]);
        wait_until(WAIT, || window.held_session(&sibling).is_some()).expect("the database to reopen");

        assert_eq!(test.services.sessions.window_for(&sibling), Some(window.id()));
        assert_eq!(test.recorded(), [test.key(), sibling]);
    }

    /// A connection that fails at launch keeps the databases restored
    /// with it, and Try Again opens them beside it.
    #[gtk4::test]
    fn a_database_restored_with_a_failed_connection_reopens_on_retry() {
        let test = TestWindow::with_script(
            "RestoreDatabaseRetry",
            Script {
                network: true,
                establish: vec![crate::ui::session_window::tests::refused()],
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        crate::test_support::finish_on_main(WAIT, async move {
            tablepro_core::credentials::SecretVault::store(
                &*vault,
                id,
                tablepro_core::credentials::SecretKind::DatabasePassword,
                &secrecy::SecretString::from("s3cret"),
                "label",
            )
            .await
        })
        .expect("the store to end")
        .expect("the password stored");
        let sibling = SessionKey::SavedIn {
            id,
            database: "analytics".to_owned(),
        };

        let window = test.restored_window_of(&[test.key(), sibling.clone()]);
        wait_until(WAIT, || window.page_name() == "connect-failed").expect("the failed page");
        window.send(SessionWindowInput::RetryConnect);

        wait_until(WAIT, || window.held_session(&sibling).is_some()).expect("the database to reopen");
    }

    /// Opening the failed connection again from the picker, not Try Again,
    /// reopens the databases restored with it too.
    #[gtk4::test]
    fn a_database_restored_with_a_failed_connection_reopens_when_it_is_opened_again() {
        let test = TestWindow::with_script(
            "RestoreDatabaseReopen",
            Script {
                network: true,
                establish: vec![crate::ui::session_window::tests::refused()],
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        crate::test_support::finish_on_main(WAIT, async move {
            tablepro_core::credentials::SecretVault::store(
                &*vault,
                id,
                tablepro_core::credentials::SecretKind::DatabasePassword,
                &secrecy::SecretString::from("s3cret"),
                "label",
            )
            .await
        })
        .expect("the store to end")
        .expect("the password stored");
        let sibling = SessionKey::SavedIn {
            id,
            database: "analytics".to_owned(),
        };

        let window = test.restored_window_of(&[test.key(), sibling.clone()]);
        wait_until(WAIT, || window.page_name() == "connect-failed").expect("the failed page");
        window.send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));

        wait_until(WAIT, || window.held_session(&sibling).is_some()).expect("the database to reopen");
    }

    #[gtk4::test]
    fn a_missing_file_is_forgotten_and_a_retry_records_it_again() {
        let test = TestWindow::picker("RestoreMissing");
        let key = test.file_key("later.db");

        let window = test.restored_window(&key);
        wait_for(&window, "connect-failed");
        assert!(test.recorded().is_empty(), "a file that is gone stayed recorded");

        std::fs::write(test.dir().join("later.db"), b"").expect("create the file");
        window.send(SessionWindowInput::RetryConnect);
        wait_for(&window, "workspace");

        assert_eq!(test.recorded(), [key]);
    }
}
