use futures::future::BoxFuture;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_session::registry::FileIdentity;
use tablepro_session::{ConnectIntent, ConnectSource, SessionClaim, SessionKey};
use tablepro_storage::{CredentialDemand, SavedConnection};
use tokio_util::sync::CancellationToken;

use super::connect_work::{connect_work, discard_pending, source_name, unadopted};
use super::resolve_file_identity::{FileResolveError, FileTarget, ResolvedFile, resolve_file_blocking};
use super::session_page::{FailedConnect, PendingConnect, SessionPage, TakenFailure, source_key};
use super::session_window_command::{AttemptError, ConnectFailure, Connected, SessionWindowCommand};
use super::session_window_input::SessionWindowInput;
use super::{SessionWindow, connections, file_failure_message};
use crate::runtime::DeliverInput;
use crate::services::connection_link::without_password;
use crate::ui::connect_dialog::{ConnectDialogMode, ConnectSubmission};

impl SessionWindow {
    /// The claim for a connect to `key`, unless the window shows that
    /// session already, which comes forward, or connects it already. A
    /// failed page about another key goes first; one about this key hands
    /// its claim over, since the dialog may be editing that connection.
    fn claim_for(&self, key: &SessionKey) -> Option<SessionClaim> {
        if self.holds_session(key) {
            self.show_session(key);
            return None;
        }
        if self.is_connecting(key) {
            return None;
        }
        match self.imp().failed.take() {
            Some(FailedConnect {
                claim,
                source,
                failure,
                databases,
            }) if claim.key() == key => {
                // The connect this claim starts takes them, as it takes
                // a failure beside the window's sessions.
                self.imp()
                    .failures
                    .borrow_mut()
                    .insert(key.clone(), (source, failure, databases));
                Some(claim)
            }
            failed => {
                let left = failed.is_some();
                drop(failed);
                let claim = self.claim(key.clone());
                if claim.is_none() && left {
                    self.render();
                }
                claim
            }
        }
    }

    /// Every connect starts here, whatever asked for it: the picker, the
    /// tree, the connect dialog, a file, a restore, a Try Again or MCP.
    fn connect(&self, source: ConnectSource, demand: CredentialDemand) {
        if let Some(claim) = self.claim_for(&source_key(&source)) {
            self.start_connect(claim, source, None, demand);
        }
    }

    /// Connect with the failed page's claim when there is one, else as
    /// any connect does.
    /// Connect `source` with `claim`, or a claim of its own, and open
    /// `databases` beside it once it joins: a reconnect's or a restore's.
    pub(super) fn connect_reopening(
        &self,
        claim: Option<SessionClaim>,
        source: ConnectSource,
        demand: CredentialDemand,
        databases: Vec<String>,
    ) {
        let key = source_key(&source);
        let claim = match claim {
            Some(claim) => claim,
            None => match self.claim_for(&key) {
                Some(claim) => claim,
                None => {
                    self.open_beside(&key, databases);
                    return;
                }
            },
        };
        if let Some(mut pending) = self.spawn_connect(claim, source, None, demand) {
            pending.databases.extend(databases);
            self.imp().connects.borrow_mut().push(pending);
        }
        self.connects_changed();
    }

    /// Open `databases` beside the connection under `key` that is open or
    /// connecting already, in this window or the one that holds it.
    fn open_beside(&self, key: &SessionKey, databases: Vec<String>) {
        let SessionKey::Saved(id) = *key else {
            return;
        };
        if self.holds_session(key) {
            for database in databases {
                self.open_database(id, database);
            }
            return;
        }
        let joined = {
            let mut connects = self.imp().connects.borrow_mut();
            match connects.iter_mut().find(|pending| pending.claim.key() == key) {
                Some(pending) => {
                    pending.databases.extend(databases.iter().cloned());
                    true
                }
                None => false,
            }
        };
        if joined {
            return;
        }
        // Another window holds the connection, and its databases open
        // there.
        let owner = self
            .state()
            .and_then(|state| state.context.sessions.window_for(key))
            .filter(|owner| *owner != self.id());
        let owner = owner.and_then(|owner| {
            self.application()?
                .windows()
                .into_iter()
                .filter_map(|window| window.downcast::<SessionWindow>().ok())
                .find(|window| window.id() == owner)
        });
        if let Some(owner) = owner {
            owner.open_beside(key, databases);
        }
    }

    pub(super) fn connect_with(&self, claim: Option<SessionClaim>, source: ConnectSource, demand: CredentialDemand) {
        match claim {
            Some(claim) => self.start_connect(claim, source, None, demand),
            None => self.connect(source, demand),
        }
    }

    pub(super) fn on_open_saved(&self, saved: SavedConnection) {
        // A picker another window deleted the entry under still lists it.
        match self.saved_as_stored(&saved) {
            Some(saved) => self.connect(ConnectSource::Saved(Box::new(saved)), CredentialDemand::default()),
            None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
        }
    }

    /// The file is resolved off the GTK thread: canonicalizing its path
    /// and matching it against the saved connections read the disk.
    pub(super) fn on_open_file(&self, file: gio::File) {
        let Some(state) = self.state() else {
            return;
        };
        self.imp().opening_file.set(true);
        let path = file.path();
        let uri = file.uri().to_string();
        let resolving_uri = uri.clone();
        let connections = state.services.storage.connections().clone();
        let drivers = state.services.drivers.clone();
        let resolving = state
            .services
            .tasks
            .spawn_blocking_task(move || resolve_file_blocking(path, resolving_uri, &connections, &drivers));
        let input = self.input();
        glib::spawn_future_local(async move {
            let resolved = resolving.await.unwrap_or_else(|failure| ResolvedFile {
                uri,
                target: Err(FileResolveError::Interrupted(failure)),
            });
            if let Some(input) = input {
                input.deliver(SessionWindowInput::FileResolved(Box::new(resolved)));
            }
        });
    }

    /// A file restored under a key it no longer resolves to would be
    /// reopened under both, so that key is forgotten.
    pub(super) fn on_file_resolved(&self, resolved: ResolvedFile) {
        self.imp().opening_file.set(false);
        let ResolvedFile { uri, target } = resolved;
        let arrived = SessionKey::File(uri.clone());
        self.end_restore(&arrived);
        match target {
            Ok(FileTarget::Saved(saved)) => {
                self.forget_unclaimed(&arrived);
                self.on_open_saved(*saved);
            }
            Ok(FileTarget::File(identity)) => {
                if identity.uri != uri {
                    self.forget_unclaimed(&arrived);
                }
                self.connect(ConnectSource::File(identity), CredentialDemand::default());
            }
            Ok(FileTarget::Script) => {
                self.forget_unclaimed(&arrived);
                self.on_open_script(gio::File::for_uri(&uri));
            }
            Err(error) => {
                tracing::warn!(%error, uri = %without_password(&uri), "could not open the file");
                self.forget_unclaimed(&arrived);
                let message = file_failure_message(&uri, &error);
                if !matches!(self.page(), SessionPage::Picker | SessionPage::Failed) {
                    self.show_toast(&message);
                    return;
                }
                let Some(claim) = self.claim_for(&arrived) else {
                    return;
                };
                self.show_failure(FailedConnect {
                    claim,
                    source: ConnectSource::File(FileIdentity::new(None, uri)),
                    failure: ConnectFailure::new(message),
                    databases: Vec::new(),
                });
            }
        }
    }

    /// The dialog may be editing a connection the window shows or already
    /// connects, or one open in another window: its edits are kept for
    /// that connection's next connect.
    pub(super) fn on_connect_from_dialog(&self, submission: ConnectSubmission) {
        let ConnectSubmission { request, pending_save } = submission;
        let key = SessionKey::Saved(pending_save.connection.id);
        match self.claim_for(&key) {
            Some(claim) => self.start_connect(
                claim,
                ConnectSource::Intent(Box::new(ConnectIntent {
                    key,
                    request,
                    pending_save: Some(pending_save),
                })),
                None,
                CredentialDemand::default(),
            ),
            None => self.persist_pending_save(pending_save),
        }
    }

    fn start_connect(
        &self,
        claim: SessionClaim,
        source: ConnectSource,
        answer: Option<bool>,
        demand: CredentialDemand,
    ) {
        if let Some(pending) = self.spawn_connect(claim, source, answer, demand) {
            self.imp().connects.borrow_mut().push(pending);
        }
        self.connects_changed();
    }

    /// Start connecting `source` under a new id, and give back what the
    /// window keeps of it. `answer` is how the user chose to open a
    /// database file on a filesystem whose locking the engines cannot
    /// trust, once asked. The key's last failure goes: this connect
    /// speaks for it now.
    pub(super) fn spawn_connect(
        &self,
        claim: SessionClaim,
        source: ConnectSource,
        answer: Option<bool>,
        demand: CredentialDemand,
    ) -> Option<PendingConnect> {
        let state = self.state()?;
        let imp = self.imp();
        let id = imp.next_connect.get().wrapping_add(1);
        imp.next_connect.set(id);
        let key = claim.key();
        // Whatever brings a failed connection back reopens the other
        // databases its failure kept.
        let databases = match imp.failures.borrow_mut().remove(key) {
            Some((_, _, databases)) => {
                if let Some(tree) = self.shell().and_then(|shell| shell.tree()) {
                    tree.set_failure(key, None);
                }
                databases
            }
            None => Vec::new(),
        };
        let cancel = CancellationToken::new();
        let check = self.file_check(&source, answer);
        let work = connect_work(state, &source, check, demand, cancel.clone());
        self.deliver_attempt(work, id);
        Some(PendingConnect {
            id,
            claim,
            source,
            cancel,
            demand,
            databases,
        })
    }

    /// The tree and the page follow the window's connects.
    pub(super) fn connects_changed(&self) {
        self.sync_tree();
        self.render();
    }

    /// The tree shows a row connecting for each connect the window runs,
    /// and sets none itself.
    pub(super) fn sync_tree(&self) {
        let Some(shell) = self.shell() else {
            return;
        };
        let connects: Vec<(SessionKey, String)> = self
            .imp()
            .connects
            .borrow()
            .iter()
            .map(|pending| (pending.claim.key().clone(), source_name(&pending.source)))
            .collect();
        if let Some(tree) = shell.tree() {
            tree.set_connects(&connects);
        }
    }

    /// Stop the connect for `key`. A result that still lands finds none
    /// waiting for it and is closed.
    pub(super) fn stop_connecting(&self, key: &SessionKey) {
        let stopped = {
            let mut connects = self.imp().connects.borrow_mut();
            connects
                .iter()
                .position(|pending| pending.claim.key() == key)
                .map(|position| connects.remove(position))
        };
        if let Some(stopped) = stopped {
            self.drop_connect(stopped);
            self.connects_changed();
        }
    }

    /// Stop every connect the window runs.
    pub(super) fn stop_connects(&self) {
        let stopped = match self.imp().connects.try_borrow_mut() {
            Ok(mut connects) => std::mem::take(&mut *connects),
            Err(_) => {
                tracing::warn!("the window's connects were stopped while they were read");
                return;
            }
        };
        for pending in stopped {
            self.drop_connect(pending);
        }
    }

    pub(super) fn drop_connect(&self, pending: PendingConnect) {
        let PendingConnect { claim, cancel, .. } = pending;
        cancel.cancel();
        let key = claim.key().clone();
        drop(claim);
        self.forget_session(&key);
    }

    fn deliver_attempt(&self, work: BoxFuture<'static, Result<Connected, AttemptError>>, id: u64) {
        let Some(state) = self.state() else {
            return;
        };
        let input = self.input();
        let (tasks, hold) = (state.services.tasks.clone(), state.services.hold());
        crate::runtime::spawn_and_deliver(&state.services.tasks, work, move |outcome| {
            let result = outcome.unwrap_or_else(|failure| {
                Err(AttemptError::Failed(ConnectFailure::new(
                    crate::ui::error_text::task_failure_message(&failure),
                )))
            });
            let Some(input) = input else {
                return;
            };
            let attempt = SessionWindowCommand::Attempt { id, result };
            if let Err(unsent) = input.send(SessionWindowInput::Command(Box::new(attempt)))
                && let Some(pending) = unadopted(unsent.0)
            {
                discard_pending(pending, &tasks, &*hold);
            }
        });
    }

    /// The connecting page's Stop stops every connect, since the window
    /// has nothing else; the failed page's Choose Connection leaves it.
    pub(super) fn on_cancel_connect(&self) {
        match self.page() {
            SessionPage::Connecting(_) => self.stop_connects(),
            SessionPage::Failed => drop(self.imp().failed.take()),
            SessionPage::Picker | SessionPage::Shell | SessionPage::Setup => return,
        }
        self.connects_changed();
    }

    // The failure page's buttons act on the connect that failed.
    pub(super) fn on_failed(&self, act: impl FnOnce(&SessionKey)) {
        if let Some(key) = self.failed_key() {
            act(&key);
        }
    }

    fn failed_key(&self) -> Option<SessionKey> {
        self.imp()
            .failed
            .borrow()
            .as_ref()
            .map(|failed| failed.claim.key().clone())
    }

    /// Read the last failure for `key`: the failed page's, or one beside
    /// the window's sessions.
    pub(super) fn with_failure<R>(
        &self,
        key: &SessionKey,
        read: impl FnOnce(&ConnectSource, &ConnectFailure) -> R,
    ) -> Option<R> {
        let imp = self.imp();
        if let Some(failed) = imp.failed.borrow().as_ref().filter(|failed| failed.claim.key() == key) {
            return Some(read(&failed.source, &failed.failure));
        }
        imp.failures
            .borrow()
            .get(key)
            .map(|(source, failure, _)| read(source, failure))
    }

    /// Take the last failure for `key` to act on it, with the failed
    /// page's claim when it is the page's.
    pub(super) fn take_failure(&self, key: &SessionKey) -> Option<TakenFailure> {
        let imp = self.imp();
        let page = imp.failed.borrow_mut().take_if(|failed| failed.claim.key() == key);
        if let Some(FailedConnect {
            claim,
            source,
            databases,
            ..
        }) = page
        {
            return Some(TakenFailure {
                claim: Some(claim),
                source,
                databases,
            });
        }
        let (source, _, databases) = imp.failures.borrow_mut().remove(key)?;
        if let Some(tree) = self.shell().and_then(|shell| shell.tree()) {
            tree.set_failure(key, None);
        }
        Some(TakenFailure {
            claim: None,
            source,
            databases,
        })
    }

    /// Drop the last failure for `key` beside the window's sessions, and
    /// the tree's row for it when no saved connection names it.
    pub(super) fn forget_failure(&self, key: &SessionKey) {
        if self.imp().failures.borrow_mut().remove(key).is_some()
            && let Some(tree) = self.shell().and_then(|shell| shell.tree())
        {
            tree.set_failure(key, None);
        }
    }

    /// Connect again from where the failed connect came from, reading
    /// the keyring again.
    pub(super) fn on_retry_connect(&self, key: &SessionKey) {
        if let Some(taken) = self.take_failure(key) {
            self.reconnect(taken, CredentialDemand::default());
        }
    }

    /// Connect `source` again as it is now: a file is resolved again,
    /// since it may have moved, and a saved connection read as saved now,
    /// since another window may have edited or deleted it.
    pub(super) fn reconnect(&self, taken: TakenFailure, demand: CredentialDemand) {
        let TakenFailure {
            claim,
            source,
            databases,
        } = taken;
        match source {
            ConnectSource::File(identity) => {
                drop(claim);
                self.render();
                self.on_open_file(gio::File::for_uri(&identity.uri));
            }
            ConnectSource::Saved(saved) => match self.saved_as_stored(&saved) {
                Some(current) => {
                    self.connect_reopening(claim, ConnectSource::Saved(Box::new(current)), demand, databases)
                }
                None => {
                    drop(claim);
                    self.render();
                    self.show_toast(&crate::i18n::gettext("The connection was deleted."));
                }
            },
            // An edited connection's retry brings its databases back too.
            source => self.connect_reopening(claim, source, demand, databases),
        }
    }

    /// Edit Connection for a failed connect. A saved connection opens as
    /// an Edit of the entry as saved now, whose Save connects again; a
    /// new one reopens the connect dialog on what was typed.
    pub(super) fn on_edit_connection(&self, key: &SessionKey) {
        let edit = self.with_failure(key, |source, failure| {
            (
                match source {
                    ConnectSource::Saved(saved) => Some((**saved).clone()),
                    _ => None,
                },
                connections::prefill_for(source),
                failure.remedy.map(crate::ui::connect_dialog::remedy_field),
            )
        });
        let Some((saved, prefill, focus)) = edit else {
            return;
        };
        match (saved, prefill) {
            (Some(saved), _) => match self.saved_as_stored(&saved) {
                Some(current) => self.present_connect_dialog(ConnectDialogMode::Edit(Box::new(current)), None, focus),
                None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
            },
            (None, Some(prefill)) => {
                // What was typed becomes a new connection, under another
                // id, so this failure is left with nothing to try again.
                self.forget_failure(key);
                self.present_connect_dialog(ConnectDialogMode::Create, Some(prefill), focus);
            }
            (None, None) => {}
        }
    }
}
