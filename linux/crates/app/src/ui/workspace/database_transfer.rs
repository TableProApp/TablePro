use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::dialect::DatabaseLayout;
use tablepro_core::import::{SqlImportOptions, SqlImportProgress, SqlImportReport, run_sql_import};
use tablepro_core::{EditorSessionOptions, FileEndpoint, FileFormat, WriteGate};
use tablepro_session::Session;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::{WorkspaceInput, WorkspaceModel};
use crate::runtime::DeliverInput;
use crate::services::import_file;
use crate::ui::connect_dialog::{DatabaseFiles, database_file_dialog};
use crate::ui::dump_dialog::DumpDialogInit;
use crate::ui::export::{BackupJob, ExportLedger};
use crate::ui::sql_import_dialog::{SqlImportDialog, SqlImportDialogInit};

/// How often the import dialog's progress moves at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// Whether the session's engine writes a SQL dump and runs one back.
pub(crate) fn dumps(session: &Session) -> bool {
    session.sql_transfer().dumps
}

/// Whether the session's engine copies a database into another file.
pub(crate) fn backs_up_to_file(session: &Session) -> bool {
    session
        .driver()
        .capabilities()
        .file_format()
        .is_some_and(|format| format.backs_up_to_file)
}

/// Whether the session's database may be replaced from a local backup
/// file: its engine supports file backups, and neither the connection
/// nor its Safe Mode is read-only.
pub(crate) fn restores_from_file(session: &Session) -> bool {
    backs_up_to_file(session) && !session.read_only() && !session.safe_mode().blocks_writes()
}

/// Whether a SQL file may run on the session: its engine has a dump, and
/// neither the connection nor its Safe Mode is read-only.
pub(crate) fn imports_sql(session: &Session) -> bool {
    session.sql_transfer().imports()
}

/// The main menu's database transfers, and the steps they come back
/// with.
#[derive(Debug)]
pub(crate) enum TransferInput {
    ExportDatabase,
    BackupDatabase,
    RestoreDatabase,
    ImportSqlFile,
    /// The file Import SQL File chose, with its size and whether it is
    /// a pipe or a device, as GIO read them.
    ImportSqlFileChosen {
        file: gio::File,
        size: u64,
        special: bool,
    },
}

impl WorkspaceModel {
    pub(super) fn on_transfer(&self, input: TransferInput) {
        match input {
            TransferInput::ExportDatabase => self.on_export_database(),
            TransferInput::BackupDatabase => self.on_backup_database(),
            TransferInput::RestoreDatabase => self.on_restore_database(),
            TransferInput::ImportSqlFile => self.on_import_sql_file(),
            TransferInput::ImportSqlFileChosen { file, size, special } => {
                self.on_import_sql_file_chosen(file, size, special);
            }
        }
    }

    /// Back Up Database: the file to write, then the copy.
    fn on_backup_database(&self) {
        let Some(session) = self.context.active.get() else {
            self.show_toast(&crate::i18n::gettext("Connect to a database first."));
            return;
        };
        if !backs_up_to_file(&session) {
            self.show_error_alert(
                &crate::i18n::gettext("Could Not Back Up"),
                &crate::i18n::gettext("This database cannot be backed up to a file."),
            );
            return;
        }
        let Some(window) = self.window() else {
            return;
        };
        glib::spawn_future_local(choose_backup_file(
            window,
            self.exports.clone(),
            session,
            self.input.clone(),
        ));
    }

    /// Restore Database: the backup file to read, a confirmation, then
    /// replacing the open database.
    fn on_restore_database(&self) {
        let Some(session) = self.context.active.get() else {
            self.show_toast(&crate::i18n::gettext("Connect to a database first."));
            return;
        };
        if !backs_up_to_file(&session) {
            self.show_error_alert(
                &crate::i18n::gettext("Could Not Restore"),
                &crate::i18n::gettext("This database cannot be restored from a file."),
            );
            return;
        }
        if session.read_only() || session.safe_mode().blocks_writes() {
            self.show_error_alert(
                &crate::i18n::gettext("Could Not Restore"),
                &crate::i18n::gettext("This connection is read-only."),
            );
            return;
        }
        let Some(window) = self.window() else {
            return;
        };
        glib::spawn_future_local(choose_restore_file(
            window,
            self.imports.clone(),
            session,
            self.context.tasks.clone(),
            self.input.clone(),
        ));
    }

    /// Export Database: the scope and options, then the file to write.
    fn on_export_database(&self) {
        let Some(session) = self.context.active.get() else {
            self.show_toast(&crate::i18n::gettext("Connect to a database first."));
            return;
        };
        if !dumps(&session) {
            self.show_error_alert(
                &crate::i18n::gettext("Could Not Export"),
                &crate::i18n::gettext("This database cannot be exported as a SQL file."),
            );
            return;
        }
        let Some(window) = self.window() else {
            return;
        };
        let exports = self.exports.clone();
        let database = session
            .database()
            .map_or_else(|| session.metadata().name.clone(), str::to_owned);
        let layout = session
            .current_dialect()
            .map_or(DatabaseLayout::Single, |dialect| dialect.database_layout());
        let reading = session.clone();
        glib::spawn_future_local(async move {
            // The catalog's schemas are cached; a read that fails leaves
            // the whole database as the only choice.
            let schemas = match layout {
                DatabaseLayout::WithSchemas => reading
                    .schemas()
                    .await
                    .map(|schemas| {
                        schemas
                            .iter()
                            .filter(|schema| !schema.is_system)
                            .map(|schema| schema.name.clone())
                            .collect()
                    })
                    .unwrap_or_default(),
                DatabaseLayout::Single | DatabaseLayout::AsSchemas => Vec::new(),
            };
            crate::ui::dump_dialog::present(DumpDialogInit {
                parent: window,
                exports,
                session: reading,
                database,
                schemas,
            });
        });
    }

    /// Import SQL File: the file, then its options, its progress and
    /// what it did, in one dialog.
    fn on_import_sql_file(&self) {
        let Some(session) = self.context.active.get() else {
            self.show_toast(&crate::i18n::gettext("Connect to a database first."));
            return;
        };
        if !imports_sql(&session) {
            let message = match dumps(&session) {
                true => crate::i18n::gettext("This connection is read-only."),
                false => crate::i18n::gettext("This database cannot run a SQL file."),
            };
            self.show_error_alert(&crate::i18n::gettext("Could Not Import"), &message);
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&crate::i18n::gettext("SQL files")));
        filter.add_suffix("sql");
        filter.add_suffix("gz");
        filter.add_mime_type("application/sql");
        filter.add_mime_type("application/gzip");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let file_dialog = gtk::FileDialog::builder()
            .title(crate::i18n::gettext("Import SQL File"))
            .modal(true)
            .default_filter(&filter)
            .filters(&filters)
            .build();
        let input = self.input.clone();
        file_dialog.open(self.window().as_ref(), gio::Cancellable::NONE, move |chosen| {
            let Ok(file) = chosen else {
                return;
            };
            glib::spawn_future_local(async move {
                let info = file
                    .query_info_future(
                        "standard::type,standard::size",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT,
                    )
                    .await
                    .ok();
                let special = info.as_ref().is_some_and(|info| {
                    info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_TYPE) && info.file_type() == gio::FileType::Special
                });
                let size = info
                    .filter(|info| info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE))
                    .and_then(|info| u64::try_from(info.size()).ok())
                    .unwrap_or(0);
                input.deliver(WorkspaceInput::Transfer(TransferInput::ImportSqlFileChosen {
                    file,
                    size,
                    special,
                }));
            });
        });
    }

    fn on_import_sql_file_chosen(&self, file: gio::File, size: u64, special: bool) {
        let Some(session) = self.context.active.get() else {
            return;
        };
        let path = match file.path() {
            // Opening a pipe or a device waits for a writer that may
            // never come.
            Some(_) if special => {
                self.show_error_alert(
                    &crate::i18n::gettext("Could Not Import"),
                    &crate::i18n::gettext("Choose a file, not a pipe or a device."),
                );
                return;
            }
            Some(path) => path,
            None => {
                self.show_error_alert(
                    &crate::i18n::gettext("Could Not Import"),
                    &crate::i18n::gettext("Choose a file on this computer."),
                );
                return;
            }
        };
        let file_name = file.basename().map_or_else(
            || file.parse_name().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let transfer = session.sql_transfer();
        let init = SqlImportDialogInit {
            file_name,
            file_size: size,
            connection: session.metadata().name.clone(),
            transactional: transfer.one_transaction,
            confirms_writes: transfer.import == Some(WriteGate::Confirm),
        };
        let running: Rc<RefCell<Option<CancellationToken>>> = Rc::default();
        let stopping = running.clone();
        let started = Rc::new(RefCell::new(None::<StartImport>));
        let starting = started.clone();
        let dialog = SqlImportDialog::new(
            &init,
            move |options| {
                if let Some(start) = starting.borrow_mut().take() {
                    start.run(options);
                }
            },
            move || {
                if let Some(cancel) = stopping.borrow().as_ref() {
                    cancel.cancel();
                }
            },
        );
        started.replace(Some(StartImport {
            session,
            path,
            running,
            dialog: Rc::downgrade(&dialog),
            imports: self.imports.clone(),
            tasks: self.context.tasks.clone(),
            input: self.input.clone(),
        }));
        if let Some(parent) = self.dialog_parent() {
            dialog.present(&parent);
        }
        // The dialog lives while it is shown: it cannot close during an
        // import, and once closed it lets itself go.
        let keeper = Rc::new(RefCell::new(Some(dialog.clone())));
        dialog.dialog().connect_closed(move |_| {
            keeper.borrow_mut().take();
        });
    }
}

/// What Import needs once its button is clicked.
struct StartImport {
    session: Arc<Session>,
    path: std::path::PathBuf,
    /// The running import's stop, which the dialog's Stop fires.
    running: Rc<RefCell<Option<CancellationToken>>>,
    dialog: std::rc::Weak<SqlImportDialog>,
    imports: Rc<super::import_ledger::ImportLedger>,
    tasks: tablepro_session::runtime::Tasks,
    input: super::WorkspaceSender,
}

impl StartImport {
    fn run(self, options: SqlImportOptions) {
        let Some(ticket) = self.imports.begin() else {
            if let Some(dialog) = self.dialog.upgrade() {
                dialog.show_failure(&crate::i18n::gettext("The window is closing."));
            }
            return;
        };
        // The dialog's Stop and the window's close stop the same import.
        let cancel = ticket.cancel.clone();
        self.running.replace(Some(cancel.clone()));
        let (progress, mut seen) = watch::channel(SqlImportProgress::default());
        let dialog = self.dialog.clone();
        glib::spawn_future_local(async move {
            while seen.changed().await.is_ok() {
                let latest = *seen.borrow_and_update();
                let Some(dialog) = dialog.upgrade() else {
                    return;
                };
                dialog.show_progress(latest);
                drop(dialog);
                glib::timeout_future(PROGRESS_EVERY).await;
            }
        });
        let work = import(
            self.session.clone(),
            self.tasks.clone(),
            self.path,
            options,
            progress,
            cancel,
        );
        let imports = self.imports.clone();
        let input = self.input.clone();
        let dialog = self.dialog;
        let _delivery = crate::runtime::spawn_and_deliver(&self.tasks, work, move |finished| {
            imports.settle(ticket.id);
            input.deliver(WorkspaceInput::SchemaChanged {
                schema: None,
                table: None,
            });
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            match finished {
                Ok(Ok(report)) => dialog.show_report(&report),
                Ok(Err(message)) => dialog.show_failure(&message),
                Err(failure) => dialog.show_failure(&crate::ui::error_text::task_failure_message(&failure)),
            }
        });
    }
}

/// Open an editor session of the import's own and run the file on it, so
/// what the file sets stays on that session, then close it.
async fn import(
    session: Arc<Session>,
    tasks: tablepro_session::runtime::Tasks,
    path: std::path::PathBuf,
    options: SqlImportOptions,
    progress: watch::Sender<SqlImportProgress>,
    cancel: CancellationToken,
) -> Result<SqlImportReport, String> {
    let Some(dialect) = session.current_dialect() else {
        return Err(crate::i18n::gettext("Connect to a database first."));
    };
    let file = tasks
        .spawn_blocking_task(move || import_file::open_import_file_blocking(&path))
        .await
        .map_err(|failure| crate::ui::error_text::task_failure_message(&failure))?
        .map_err(|error| {
            crate::i18n::gettext_f("The file cannot be read: {detail}", &[("detail", &error.to_string())])
        })?;
    let editor = session
        .open_editor_session(EditorSessionOptions::default(), &cancel)
        .await
        .map_err(|error| crate::ui::error_text::operation_error_message(&error))?;
    let mut report_progress = move |latest: SqlImportProgress| {
        progress.send_replace(latest);
    };
    let report = run_sql_import(
        editor.as_ref(),
        &*dialect,
        Box::new(file),
        options,
        &mut report_progress,
        &cancel,
    )
    .await;
    editor.close().await;
    tracing::info!(
        statements = report.statements,
        failed = report.failed,
        end = ?report.end,
        "ran a SQL file"
    );
    Ok(report)
}

async fn choose_backup_file(
    parent: adw::ApplicationWindow,
    exports: Rc<ExportLedger>,
    session: Arc<Session>,
    input: super::WorkspaceSender,
) {
    let files = DatabaseFiles::of(session.driver());
    let dialog = database_file_dialog(&crate::i18n::gettext("Back Up Database"), files.as_ref());
    let today = glib::DateTime::now_local()
        .and_then(|now| now.format("%Y-%m-%d"))
        .map(String::from)
        .unwrap_or_default();
    let name = backup_file_name(
        session.file().map(FileEndpoint::path),
        &session.metadata().name,
        files.as_ref().map(|files| &files.format),
        &today,
    );
    dialog.set_initial_name(Some(&name));
    // Cancelling the chooser is the only way it fails without a file.
    let Ok(destination) = dialog.save_future(Some(&parent)).await else {
        return;
    };
    // The engine writes the file itself, so it needs a path and not a GIO stream.
    let Some(path) = destination.path() else {
        input.deliver(WorkspaceInput::ShowAlert {
            title: crate::i18n::gettext("Could Not Back Up"),
            body: crate::i18n::gettext("Choose a file on this computer."),
        });
        return;
    };
    let _ = exports.begin_backup(BackupJob {
        destination,
        path,
        session,
    });
}

async fn choose_restore_file(
    parent: adw::ApplicationWindow,
    imports: Rc<super::import_ledger::ImportLedger>,
    session: Arc<Session>,
    tasks: tablepro_session::runtime::Tasks,
    input: super::WorkspaceSender,
) {
    let files = DatabaseFiles::of(session.driver());
    let dialog = database_file_dialog(&crate::i18n::gettext("Restore Database"), files.as_ref());
    // Cancelling the chooser is the only way it fails without a file.
    let Ok(source) = dialog.open_future(Some(&parent)).await else {
        return;
    };
    let info = source
        .query_info_future("standard::type", gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT)
        .await
        .ok();
    let special = info.as_ref().is_some_and(|info| {
        info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_TYPE) && info.file_type() == gio::FileType::Special
    });
    let Some(path) = source.path() else {
        input.deliver(WorkspaceInput::ShowAlert {
            title: crate::i18n::gettext("Could Not Restore"),
            body: crate::i18n::gettext("Choose a file on this computer."),
        });
        return;
    };
    if special {
        input.deliver(WorkspaceInput::ShowAlert {
            title: crate::i18n::gettext("Could Not Restore"),
            body: crate::i18n::gettext("Choose a file, not a pipe or a device."),
        });
        return;
    }
    let file_name = source.basename().map_or_else(
        || source.parse_name().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let alert = adw::AlertDialog::new(
        Some(&crate::i18n::gettext("Restore Database?")),
        Some(&crate::i18n::gettext_f(
            "Restoring {file} replaces {database}. This cannot be undone.",
            &[("file", &file_name), ("database", &session.metadata().name)],
        )),
    );
    alert.add_response("cancel", &crate::i18n::gettext("_Cancel"));
    alert.add_response("restore", &crate::i18n::gettext("_Restore"));
    alert.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    if crate::workspace::dialog_response::respond(&alert, parent.upcast_ref()).await != "restore" {
        return;
    }
    let Some(ticket) = imports.begin() else {
        input.deliver(WorkspaceInput::ShowAlert {
            title: crate::i18n::gettext("Could Not Restore"),
            body: crate::i18n::gettext("The window is closing."),
        });
        return;
    };
    let cancel = ticket.cancel.clone();
    let restoring_session = session.clone();
    let restore_path = path.clone();
    let work = async move { restoring_session.restore_from_file(&restore_path, &cancel).await };
    let _delivery = crate::runtime::spawn_and_deliver(&tasks, work, move |finished| {
        imports.settle(ticket.id);
        match finished {
            Ok(Ok(())) => {
                input.deliver(WorkspaceInput::SchemaChanged {
                    schema: None,
                    table: None,
                });
                input.deliver(WorkspaceInput::ShowToast(crate::i18n::gettext_f(
                    "Restored database from {file}",
                    &[("file", &file_name)],
                )));
            }
            Ok(Err(tablepro_session::OperationError::Cancelled)) => {
                input.deliver(WorkspaceInput::ShowToast(crate::i18n::gettext("Restore stopped.")));
            }
            Ok(Err(error)) => {
                input.deliver(WorkspaceInput::ShowAlert {
                    title: crate::i18n::gettext("Could Not Restore"),
                    body: crate::ui::error_text::restore_error_message(&error, &path),
                });
            }
            Err(failure) => {
                input.deliver(WorkspaceInput::ShowAlert {
                    title: crate::i18n::gettext("Could Not Restore"),
                    body: crate::ui::error_text::task_failure_message(&failure),
                });
            }
        }
    });
}

/// The database's own name and suffix with the date between them.
fn backup_file_name(source: Option<&Path>, connection: &str, format: Option<&FileFormat>, today: &str) -> String {
    let stem = source
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .unwrap_or(connection);
    let own = source
        .filter(|source| format.is_some_and(|format| format.names(source)))
        .and_then(Path::extension)
        .and_then(|suffix| suffix.to_str());
    let mut name = crate::ui::dump_dialog::sanitized(stem);
    if !today.is_empty() {
        name.push('-');
        name.push_str(today);
    }
    if let Some(suffix) = own.or_else(|| format.and_then(FileFormat::new_file_suffix)) {
        name.push('.');
        name.push_str(suffix);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_is_offered_under_the_databases_name_suffix_and_the_date() {
        let sqlite = tablepro_core::DatabaseDriver::capabilities(&tablepro_driver_sqlite::SqliteDriver);
        let name = |source: &str| backup_file_name(Some(Path::new(source)), "Shop", sqlite.file_format(), "2026-12-26");

        assert_eq!(name("/srv/shop.db"), "shop-2026-12-26.db");
        assert_eq!(name("/srv/shop.db3"), "shop-2026-12-26.db3");
        assert_eq!(name("/srv/shop"), "shop-2026-12-26.sqlite3");
        assert_eq!(name("/srv/shop.data"), "shop-2026-12-26.sqlite3");
        assert_eq!(
            backup_file_name(None, "Shop / EU", sqlite.file_format(), "2026-12-26"),
            "Shop _ EU-2026-12-26.sqlite3"
        );
    }
}
