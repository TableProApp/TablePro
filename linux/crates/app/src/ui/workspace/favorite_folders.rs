use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::{AdwDialogExt, AlertDialogExt};
use tablepro_storage::StorageError;
use tablepro_storage::saved_queries::{SavedQuery, SavedQueryFolder};
use uuid::Uuid;

use super::WorkspaceShell;
use crate::i18n::{gettext, gettext_f};
use crate::ui::name_prompt::{NameCheck, NamePrompt};
use crate::ui::saved_query_commands::{self, QueryChange, unavailable_text};

impl WorkspaceShell {
    pub(crate) fn move_favorite(&self, id: Uuid, folder: Option<Uuid>) {
        self.change_favorite(QueryChange::Move, async move |saved| {
            saved.saved_queries().set_folder(id, folder).await
        });
    }

    #[cfg(test)]
    pub(crate) fn create_folder(&self, name: String, parent: Option<Uuid>) {
        if let Some(connection) = self.front().and_then(|front| front.connection_id()) {
            self.create_folder_for(connection, name, parent);
        }
    }

    fn create_folder_for(&self, connection: Uuid, name: String, parent: Option<Uuid>) {
        self.change_favorites_with(
            async move |saved| {
                saved
                    .saved_query_folders()
                    .create(Some(connection), &name, parent)
                    .await
                    .map(drop)
            },
            gettext("Could not create that folder."),
            folder_failure_text,
        );
    }

    fn rename_folder(&self, id: Uuid, name: String) {
        self.change_favorites_with(
            async move |saved| saved.saved_query_folders().rename(id, &name).await,
            gettext("Could not rename that folder."),
            folder_failure_text,
        );
    }

    pub(crate) fn delete_folder(&self, id: Uuid) {
        self.change_favorites_with(
            async move |saved| saved.saved_query_folders().delete(id).await,
            gettext("Could not delete that folder."),
            folder_failure_text,
        );
    }

    pub(super) fn ask_folder_name(&self, parent: Option<SavedQueryFolder>, rename: Option<SavedQueryFolder>) {
        // A folder with no connection shows in every connection; one made inside it belongs to this one.
        let Some(connection) = rename
            .as_ref()
            .or(parent.as_ref())
            .and_then(|folder| folder.connection_id)
            .or_else(|| self.front().and_then(|front| front.connection_id()))
        else {
            return;
        };
        let title = match (&rename, &parent) {
            (Some(_), _) => gettext("Rename Folder"),
            (None, Some(_)) => gettext("New Subfolder"),
            (None, None) => gettext("New Folder"),
        };
        let verb = if rename.is_some() {
            gettext("_Rename")
        } else {
            gettext("C_reate")
        };
        let current = rename.as_ref().map_or("", |folder| folder.name.as_str());
        let (owner, beside) = match &rename {
            Some(folder) => (folder.connection_id, folder.parent_id),
            None => (Some(connection), parent.as_ref().map(|folder| folder.id)),
        };
        let taken = self.imp().favorites.get().map_or_else(Vec::new, |pane| {
            pane.folder_names(owner, beside, rename.as_ref().map(|folder| folder.id))
        });
        let unchanged = rename.as_ref().map(|folder| folder.name.clone());
        let prompt = NamePrompt::new(&title, &verb, current, move |typed| {
            folder_name_check(typed, &taken, unchanged.as_deref())
        });
        let shell = self.downgrade();
        prompt.present(self.imp().window.upgrade().as_ref(), move |name| {
            let Some(shell) = shell.upgrade() else {
                return;
            };
            match &rename {
                Some(folder) if name != folder.name => shell.rename_folder(folder.id, name),
                Some(_) => {}
                None => shell.create_folder_for(connection, name, parent.as_ref().map(|folder| folder.id)),
            }
        });
    }

    pub(super) fn ask_folder_deletion(&self, folder: SavedQueryFolder) {
        let dialog = adw::AlertDialog::new(
            Some(&gettext_f("Delete “{name}”?", &[("name", &folder.name)])),
            Some(&gettext(
                "This folder and its subfolders will be deleted. Their saved queries will move to the top level.",
            )),
        );
        dialog.add_response("cancel", &gettext("_Cancel"));
        dialog.add_response("delete", &gettext("_Delete"));
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let shell = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if let (true, Some(shell)) = (response == "delete", shell.upgrade()) {
                shell.delete_folder(folder.id);
            }
        });
        dialog.present(self.imp().window.upgrade().as_ref());
    }

    pub(super) fn ask_folder_for(&self, favorite: SavedQuery) {
        let Some(pane) = self.imp().favorites.get() else {
            return;
        };
        let folders = pane.folder_destinations(favorite.connection_id);
        let shell = self.downgrade();
        saved_query_commands::ask_folder(
            self.imp().window.upgrade().as_ref(),
            &favorite,
            folders,
            move |folder| {
                if let Some(shell) = shell.upgrade() {
                    shell.move_favorite(favorite.id, folder);
                }
            },
        );
    }
}

// Refuses what the store would, so the prompt never closes on such a name. `taken` holds the folders beside this one.
fn folder_name_check(typed: &str, taken: &[String], current: Option<&str>) -> NameCheck {
    if current == Some(typed.trim()) {
        return NameCheck::Waiting;
    }
    match SavedQueryFolder::check_name(typed, taken.iter().map(String::as_str)) {
        Ok(()) => NameCheck::Usable,
        Err(StorageError::EmptyName) => NameCheck::Waiting,
        Err(error) => NameCheck::Refused(folder_failure_text(&error, "")),
    }
}

fn folder_failure_text(error: &StorageError, fallback: &str) -> String {
    match error {
        StorageError::FolderNameTaken => gettext("That name is already used by another folder in the same place."),
        StorageError::FolderNameInvalid => gettext("Folder names cannot contain control characters."),
        StorageError::TooLarge { .. } => gettext("That folder name is too long."),
        StorageError::EmptyName => gettext("Enter a name for the folder."),
        StorageError::FolderCycle { .. } => gettext("A folder cannot be moved inside itself or one of its subfolders."),
        StorageError::NotFound => gettext("That folder was deleted elsewhere."),
        StorageError::NotInitialised => unavailable_text(),
        _ => fallback.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{finish_on_main, wait_until};
    use crate::ui::name_prompt::tests::ShownPrompt;
    use crate::ui::session_window::tests::{TestWindow, WAIT};
    use crate::workspace::{answer, visible_alert};

    fn ready(test: &TestWindow) -> tablepro_storage::SavedQueryDatabase {
        let availability = test.services.history().availability();
        wait_until(WAIT, || availability.borrow().is_ready()).expect("history ready");
        wait_until(WAIT, || test.hold.live() == 0).expect("initial work finished");
        test.services.history().saved().expect("saved queries")
    }

    fn folders(test: &TestWindow, owner: Uuid) -> Vec<SavedQueryFolder> {
        let history = test.services.history().saved().expect("saved queries");
        let task = test
            .services
            .tasks
            .spawn_task(async move { history.saved_query_folders().list(owner).await });
        finish_on_main(WAIT, task)
            .expect("read finished")
            .expect("task")
            .expect("folders")
    }

    #[gtk4::test]
    fn a_folder_write_keeps_its_hold_after_the_window_closes() {
        let test = TestWindow::connected("FolderWriteClosed");
        ready(&test);
        let owner = test.workspace().connection_id().expect("owner");
        let shell = test.window.shell().expect("shell");
        let (release, released) = tokio::sync::oneshot::channel();
        shell.change_favorites_with(
            move |saved| async move {
                released.await.expect("release write");
                saved
                    .saved_query_folders()
                    .create(Some(owner), "Reports", None)
                    .await
                    .map(drop)
            },
            "Create failed".to_owned(),
            folder_failure_text,
        );
        assert_eq!(test.hold.live(), 1);
        let held = test.hold_tokens.borrow().last().expect("folder hold").clone();
        test.window.close();
        wait_until(WAIT, || !test.window.is_visible()).expect("window closed");
        assert!(held.upgrade().is_some());
        release.send(()).expect("write still waiting");
        wait_until(WAIT, || held.upgrade().is_none()).expect("folder write finished");
        assert_eq!(folders(&test, owner)[0].name, "Reports");
    }

    #[gtk4::test]
    fn a_new_folder_dialog_keeps_the_connection_it_opened_for() {
        let test = TestWindow::connected("FolderCapturedOwner");
        ready(&test);
        let owner = test.workspace().connection_id().expect("owner");
        let shell = test.window.shell().expect("shell");
        shell.ask_folder_name(None, None);
        let prompt = ShownPrompt::wait(&test.window);
        assert!(!prompt.can_submit());
        prompt.entry.set_text("Reports");
        assert!(prompt.can_submit());
        shell.imp().front.replace(None);
        shell.reload_favorites();
        prompt.submit();
        assert_eq!(test.hold.live(), 1);
        wait_until(WAIT, || test.hold.live() == 0).expect("create finished");
        let saved = folders(&test, owner);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Reports");
        assert_eq!(saved[0].connection_id, Some(owner));
    }

    #[gtk4::test]
    fn a_taken_folder_name_is_refused_while_the_prompt_is_open() {
        let test = TestWindow::connected("FolderNameTaken");
        let history = ready(&test);
        let owner = test.workspace().connection_id().expect("owner");
        let task = test.services.tasks.spawn_task(async move {
            let folders = history.saved_query_folders();
            folders.create(Some(owner), "Reports", None).await.expect("folder");
            folders.create(Some(owner), "Archive", None).await.expect("folder");
            history.saved_queries().snapshot(owner).await.expect("snapshot")
        });
        let snapshot = finish_on_main(WAIT, task).expect("read finished").expect("task");
        let archive = snapshot
            .folders
            .iter()
            .find(|folder| folder.name == "Archive")
            .expect("archive")
            .clone();
        let shell = test.window.shell().expect("shell");
        shell.imp().favorites.get().expect("pane").show(snapshot);

        shell.ask_folder_name(None, None);
        let prompt = ShownPrompt::wait(&test.window);
        prompt.entry.set_text("reports");
        assert!(!prompt.can_submit(), "a taken name can be submitted");
        assert!(prompt.entry.has_css_class("error"));
        prompt.entry.set_text("Reports 2");
        assert!(prompt.can_submit());
        prompt.cancel();
        wait_until(WAIT, || ShownPrompt::find(&test.window).is_none()).expect("the prompt to close");

        shell.ask_folder_name(None, Some(archive));
        let prompt = ShownPrompt::wait(&test.window);
        assert!(!prompt.can_submit(), "the name it has can be submitted");
        assert!(!prompt.entry.has_css_class("error"));
        prompt.entry.set_text("Reports");
        assert!(!prompt.can_submit(), "a taken name can be submitted");
        prompt.entry.set_text("ARCHIVE");
        assert!(prompt.can_submit(), "a folder cannot change the case of its own name");
        prompt.cancel();
    }

    #[gtk4::test]
    fn choosing_the_current_destination_does_not_reorder_the_query() {
        let test = TestWindow::connected("FolderMoveUnchanged");
        let history = ready(&test);
        let owner = test.workspace().connection_id().expect("owner");
        let task = test.services.tasks.spawn_task(async move {
            let store = history.saved_queries();
            for name in ["First", "Second"] {
                store
                    .save(tablepro_storage::saved_queries::NewSavedQuery {
                        name: name.to_owned(),
                        query: "SELECT 1".to_owned(),
                        connection_id: Some(owner),
                        connection_name: "local".to_owned(),
                    })
                    .await
                    .expect("save");
            }
            store.snapshot(owner).await.expect("snapshot")
        });
        let before = finish_on_main(WAIT, task).expect("read finished").expect("task");
        let favorite = before.queries[0].clone();
        let shell = test.window.shell().expect("shell");
        shell.imp().favorites.get().expect("pane").show(before.clone());
        let history = test.services.history().saved().expect("saved queries");
        let changes = history.saved_queries().changes();
        shell.ask_folder_for(favorite.clone());
        let dialog = visible_alert(&test.window).expect("move prompt");
        assert!(!dialog.is_response_enabled("move"));
        answer(&test.window, "move");
        assert_eq!(test.hold.live(), 0);
        assert!(!changes.has_changed().expect("no change"));
        shell.move_favorite(favorite.id, None);
        wait_until(WAIT, || test.hold.live() == 0).expect("no-op finished");
        let task = test
            .services
            .tasks
            .spawn_task(async move { history.saved_queries().snapshot(owner).await });
        let after = finish_on_main(WAIT, task)
            .expect("read finished")
            .expect("task")
            .expect("snapshot");
        assert_eq!(after, before);
        assert!(!changes.has_changed().expect("no revision"));
    }

    #[gtk4::test]
    fn folder_deletion_requires_confirmation_and_preserves_queries() {
        let test = TestWindow::connected("FolderDeleteConfirmed");
        let history = ready(&test);
        let owner = test.workspace().connection_id().expect("owner");
        let task = test.services.tasks.spawn_task(async move {
            let folders = history.saved_query_folders();
            let parent = folders.create(Some(owner), "Reports", None).await.expect("parent");
            let child = folders
                .create(Some(owner), "Monthly", Some(parent))
                .await
                .expect("child");
            let saved = history
                .saved_queries()
                .save(tablepro_storage::saved_queries::NewSavedQuery {
                    name: "Report".to_owned(),
                    query: "SELECT 1".to_owned(),
                    connection_id: Some(owner),
                    connection_name: "local".to_owned(),
                })
                .await
                .expect("save");
            history
                .saved_queries()
                .move_to_folder(saved.id, Some(child), None)
                .await
                .expect("file");
            folders
                .list(owner)
                .await
                .expect("folders")
                .into_iter()
                .find(|folder| folder.id == parent)
                .expect("parent")
        });
        let parent = finish_on_main(WAIT, task).expect("read finished").expect("task");
        let shell = test.window.shell().expect("shell");
        shell.ask_folder_deletion(parent.clone());
        let dialog = visible_alert(&test.window).expect("delete prompt");
        assert_eq!(dialog.default_response().as_deref(), Some("cancel"));
        assert_eq!(
            dialog.response_appearance("delete"),
            adw::ResponseAppearance::Destructive
        );
        answer(&test.window, "cancel");
        wait_until(WAIT, || visible_alert(&test.window).is_none()).expect("cancelled");
        assert_eq!(folders(&test, owner).len(), 2);
        shell.ask_folder_deletion(parent);
        answer(&test.window, "delete");
        assert_eq!(test.hold.live(), 1);
        wait_until(WAIT, || test.hold.live() == 0).expect("deleted");
        assert!(folders(&test, owner).is_empty());
        let history = test.services.history().saved().expect("saved queries");
        let task = test
            .services
            .tasks
            .spawn_task(async move { history.saved_queries().list(Some(owner)).await });
        let saved = finish_on_main(WAIT, task)
            .expect("read finished")
            .expect("task")
            .expect("queries");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].query, "SELECT 1");
        assert_eq!(saved[0].folder_id, None);
    }

    #[test]
    fn a_folder_failure_names_the_missing_record() {
        assert_eq!(
            folder_failure_text(&StorageError::NotFound, "fallback"),
            "That folder was deleted elsewhere."
        );
        assert_eq!(
            folder_failure_text(&StorageError::FolderNameTaken, "fallback"),
            "That name is already used by another folder in the same place."
        );
    }
}
