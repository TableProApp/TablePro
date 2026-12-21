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
        if moved || (self.opens_elsewhere() && (changes_file || access.is_some())) {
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

    // A form shows none of the details, the device's settings or what a newer build wrote, so those stay.
    pub fn with_form(&self, form: SavedConnection, file: Option<FileEdit>) -> Result<SavedConnection, StorageError> {
        let database = form.database.clone();
        let mut edited = SavedConnection {
            database: self.database.clone(),
            details: self.details.clone(),
            device: self.device.clone(),
            unknown: self.unknown.clone(),
            ..form
        };
        match file {
            Some(edit) => edited.apply_file_edit(edit)?,
            None => edited.set_database_file(database),
        }
        Ok(edited)
    }
}
