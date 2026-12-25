use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::dialect::DatabaseLayout;
use tablepro_core::import::{SqlImportOptions, SqlImportProgress, SqlImportReport, run_sql_import};
use tablepro_core::{EditorSessionOptions, FileEndpoint, FileIdentity, WriteGate};
use tablepro_session::Session;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::{WorkspaceInput, WorkspaceModel};
use crate::runtime::DeliverInput;
use crate::services::import_file;
use crate::ui::dump_dialog::DumpDialogInit;
use crate::ui::export::{BackupJob, ExportLedger};
use crate::ui::sql_import_dialog::{SqlImportDialog, SqlImportDialogInit};

/// How often the import dialog's progress moves at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

/// Whether the session's engine writes a SQL dump and runs one back.
pub(crate) fn dumps(session: &Session) -> bool {
    session.sql_transfer().dumps
}

/// Whether the session's engine can write a consistent backup straight to a
/// local file without external tools.
pub(crate) fn backs_up_to_file(session: &Session) -> bool {
    session.supports_file_backup()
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
            TransferInput::ImportSqlFile => self.on_import_sql_file(),
            TransferInput::ImportSqlFileChosen { file, size, special } => {
                self.on_import_sql_file_chosen(file, size, special);
            }
        }
    }

    /// Back Up Database: choose a local destination file and write a
    /// consistent SQLite snapshot with `VACUUM INTO`.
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
        let suggested = backup_file_name(&session);
        glib::spawn_future_local(choose_backup_file(
            window,
            self.exports.clone(),
            session,
            self.context.tasks.clone(),
            self.input.clone(),
            suggested,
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
    tasks: tablepro_session::runtime::Tasks,
    input: super::WorkspaceSender,
    name: String,
) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&crate::i18n::gettext("SQLite databases")));
    filter.add_suffix("db");
    filter.add_suffix("sqlite");
    filter.add_suffix("sqlite3");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let file_dialog = gtk::FileDialog::builder()
        .title(crate::i18n::gettext("Back Up Database"))
        .modal(true)
        .initial_name(name)
        .default_filter(&filter)
        .filters(&filters)
        .build();
    // Cancelling the chooser is the only way it fails without a file.
    let Ok(destination) = file_dialog.save_future(Some(&parent)).await else {
        return;
    };
    let Some(path) = destination.path() else {
        input.deliver(WorkspaceInput::ShowAlert {
            title: crate::i18n::gettext("Could Not Back Up"),
            body: crate::i18n::gettext("Choose a file on this computer."),
        });
        return;
    };
    let source = session.file().map(|endpoint| endpoint.path().to_path_buf());
    let checked = path.clone();
    let problem = tasks
        .spawn_blocking_task(move || validate_backup_path(source.as_deref(), &checked))
        .await;
    match problem {
        Ok(Ok(())) => {
            let _ = exports.begin_backup(BackupJob {
                destination,
                path,
                session,
            });
        }
        Ok(Err(BackupPathProblem::Directory)) => {
            input.deliver(WorkspaceInput::ShowAlert {
                title: crate::i18n::gettext("Could Not Back Up"),
                body: crate::i18n::gettext("Choose a file, not a folder."),
            });
        }
        Ok(Err(BackupPathProblem::SameAsOpenDatabase)) => {
            input.deliver(WorkspaceInput::ShowAlert {
                title: crate::i18n::gettext("Could Not Back Up"),
                body: crate::i18n::gettext("Choose a different file than the open database."),
            });
        }
        Err(failure) => {
            input.deliver(WorkspaceInput::ShowAlert {
                title: crate::i18n::gettext("Could Not Back Up"),
                body: crate::ui::error_text::task_failure_message(&failure),
            });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackupPathProblem {
    Directory,
    SameAsOpenDatabase,
}

fn validate_backup_path(source: Option<&Path>, destination: &Path) -> Result<(), BackupPathProblem> {
    if std::fs::metadata(destination).is_ok_and(|meta| meta.is_dir()) {
        return Err(BackupPathProblem::Directory);
    }
    if let Some(source) = source
        && is_same_or_sidecar(source, destination)
    {
        return Err(BackupPathProblem::SameAsOpenDatabase);
    }
    Ok(())
}

fn is_same_or_sidecar(source: &Path, destination: &Path) -> bool {
    let mut bases = vec![source.to_path_buf()];
    if let Ok(canon) = std::fs::canonicalize(source) {
        bases.push(canon);
    }
    if let Some(resolved) = resolve_via_parent(source) {
        bases.push(resolved);
    }
    let mut protected = Vec::with_capacity(bases.len() * (SIDECARS.len() + 1));
    for base in bases {
        for suffix in SIDECARS {
            let mut sidecar = base.as_os_str().to_owned();
            sidecar.push(suffix);
            protected.push(PathBuf::from(sidecar));
        }
        protected.push(base);
    }
    if let Some(dest_id) = FileIdentity::of(destination)
        && protected
            .iter()
            .any(|candidate| FileIdentity::of(candidate) == Some(dest_id))
    {
        return true;
    }
    let mut targets = vec![destination.to_path_buf()];
    if let Ok(canon) = std::fs::canonicalize(destination) {
        targets.push(canon);
    }
    if let Some(resolved) = resolve_via_parent(destination) {
        targets.push(resolved);
    }
    targets
        .iter()
        .any(|target| protected.iter().any(|candidate| same_path(candidate, target)))
}

fn resolve_via_parent(path: &Path) -> Option<PathBuf> {
    let file_name = path.file_name()?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    Some(std::fs::canonicalize(parent).ok()?.join(file_name))
}

#[cfg(windows)]
fn same_path(left: &Path, right: &Path) -> bool {
    normalize_windows_path(left) == normalize_windows_path(right)
}

#[cfg(windows)]
fn normalize_windows_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
}

#[cfg(not(windows))]
fn same_path(left: &Path, right: &Path) -> bool {
    left == right
}

fn backup_file_name(session: &Session) -> String {
    let source = session.file().map(FileEndpoint::path);
    let stem = source
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .unwrap_or_else(|| session.metadata().name.as_str());
    let extension = source
        .and_then(Path::extension)
        .and_then(|ext| ext.to_str())
        .filter(|ext| matches!(ext.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3"))
        .unwrap_or("db");
    let date = glib::DateTime::now_local()
        .ok()
        .and_then(|now| now.format("%Y-%m-%d").ok())
        .map(|date| date.to_string())
        .unwrap_or_default();
    let mut name = crate::ui::dump_dialog::sanitized(stem);
    if !date.is_empty() {
        name.push('-');
        name.push_str(&date);
    }
    format!("{name}.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_validation_rejects_directories_and_active_database_sidecars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("shop.db");
        std::fs::write(&source, b"db").expect("seed");
        let other = dir.path().join("copy.db");
        let mut wal = source.as_os_str().to_owned();
        wal.push("-wal");

        assert_eq!(
            validate_backup_path(Some(&source), dir.path()),
            Err(BackupPathProblem::Directory)
        );
        assert_eq!(
            validate_backup_path(Some(&source), &source),
            Err(BackupPathProblem::SameAsOpenDatabase)
        );
        assert_eq!(
            validate_backup_path(Some(&source), Path::new(&wal)),
            Err(BackupPathProblem::SameAsOpenDatabase)
        );
        assert_eq!(validate_backup_path(Some(&source), &other), Ok(()));
    }
}
