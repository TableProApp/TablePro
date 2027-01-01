use super::{SavedConnection, offers_file_access};
use crate::error::StorageError;

// What a form did to the file, applied at the write: a sync can have moved it since the form was filled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdit {
    // The file the form was filled with, None for a new connection.
    pub from: Option<String>,
    pub file: String,
    // None where the person left the choice alone.
    pub access: Option<bool>,
}

impl SavedConnection {
    pub fn apply_file_edit(&mut self, edit: FileEdit) -> Result<(), StorageError> {
        let FileEdit { from, file, access } = edit;
        let is_left_alone = from.as_ref() == Some(&file);
        let access = access.filter(|_| offers_file_access(&self.driver_id));
        let moved = is_left_alone && access.is_some() && self.database != file;
        // A connection the Mac opens on a server keeps its file and access as they are, whatever the form shows.
        let changes_file = !is_left_alone && self.database != file;
        // A file on the SSH host is given no access: no app on the core opens it.
        let gives_remote_access = access == Some(true) && self.opens_file_on_ssh_host();
        if moved || gives_remote_access || (self.opens_elsewhere() && (changes_file || access.is_some())) {
            return Err(StorageError::ConnectionFileMoved { id: self.id });
        }
        if !is_left_alone {
            self.set_database_file(file);
        }
        if let Some(allowed) = access {
            self.set_allows_file_access(allowed);
        }
        Ok(())
    }

    // A form shows none of the details, the device's settings or what a newer build wrote, so those stay. A file's form
    // shows no tunnel to a file on the SSH host nor one switched off, so such a tunnel stays as stored now, or stays
    // absent, whatever a sync did after the form was filled.
    pub fn with_form(&self, form: SavedConnection, file: Option<FileEdit>) -> Result<SavedConnection, StorageError> {
        // A form is filled under its own engine, so a sync gave this entry another one since: the file it left alone
        // is the other engine's database now, which this engine would open or name.
        let changed_engine = self.driver_id != form.driver_id;
        if changed_engine && file.as_ref().is_some_and(|edit| edit.from.as_ref() == Some(&edit.file)) {
            return Err(StorageError::ConnectionFileMoved { id: self.id });
        }
        let database = form.database.clone();
        let oracle = form.oracle_login();
        let login = form.login_mode();
        // Set below over the stored one, since the details say part of it.
        let form = SavedConnection {
            auth_mode: self.auth_mode,
            ..form
        };
        let left_as_stored = file.is_some()
            && !changed_engine
            && self
                .ssh
                .as_ref()
                .is_none_or(|ssh| !ssh.enabled || ssh.opens_remote_file());
        let ssh = match left_as_stored {
            true => self.ssh.clone(),
            false => form.ssh.clone(),
        };
        let mut edited = SavedConnection {
            database: self.database.clone(),
            details: self.details.clone(),
            device: self.device.clone(),
            unknown: self.unknown.clone(),
            ssh,
            ..form
        };
        match file {
            Some(edit) => edited.apply_file_edit(edit)?,
            None => edited.set_database_file(database),
        }
        // The form does show these details, which name the database again.
        edited.set_oracle_login(oracle);
        edited.set_login_mode(login);
        // Access given for the local file does not follow it to the SSH host when this save turns that tunnel on.
        if edited.gives_access_on_ssh_host() && !self.gives_access_on_ssh_host() {
            edited.set_allows_file_access(false);
        }
        edited.refuse_iam_without_tls()?;
        Ok(edited)
    }
}
