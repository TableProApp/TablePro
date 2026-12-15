//! The server's variables and status counters through the FFI: one read
//! per list on an editor session of its own, so a workspace transaction
//! never sees the statement and the app reads the same rows every engine
//! spells its own way.

use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::server_settings::{ServerSetting, ServerSettingColumns, ServerSettingNames, setting_at};
use tablepro_core::{ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, SinkFlow, UserSql};
use tablepro_session::Session;
use tablepro_session::runtime::Tasks;

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::runtime::on_runtime;
use crate::session::{DatabaseSession, editor_in};

/// One server variable or status counter, as the app lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerSettingInfo {
    pub name: String,
    pub value: Option<String>,
    pub category: Option<String>,
    pub description: Option<String>,
    pub unit: Option<String>,
}

impl From<ServerSetting> for ServerSettingInfo {
    fn from(setting: ServerSetting) -> Self {
        Self {
            name: setting.name,
            value: setting.value,
            category: setting.category,
            description: setting.description,
            unit: setting.unit,
        }
    }
}

/// Which lists this engine can read. The menu opens only where one is
/// true, so an engine with neither offers no dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct ServerSettingsSupport {
    pub variables: bool,
    pub status: bool,
}

#[derive(Debug, Clone, Copy)]
enum SettingsKind {
    Variables,
    Status,
}

fn no_connection() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

fn unsupported(kind: SettingsKind) -> CoreError {
    let what = match kind {
        SettingsKind::Variables => "server variables",
        SettingsKind::Status => "server status",
    };
    CoreError::failed("settings.unsupported", format!("this engine does not show {what}"))
}

fn unreadable() -> CoreError {
    CoreError::failed("settings.unreadable", "the server's answer carried no setting name")
}

#[uniffi::export]
impl DatabaseSession {
    // The lists this engine can read, so a dialog offers no empty tab.
    pub fn server_settings_support(&self) -> ServerSettingsSupport {
        let Some(dialect) = self.session().current_dialect() else {
            return ServerSettingsSupport::default();
        };
        let Some(settings) = dialect.settings() else {
            return ServerSettingsSupport::default();
        };
        ServerSettingsSupport {
            variables: settings.variables_sql().is_some(),
            status: settings.status_sql().is_some(),
        }
    }

    // The server's variables, read on an editor session of its own.
    pub async fn server_variables(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ServerSettingInfo>, CoreError> {
        read(
            self.session().clone(),
            self.tasks().clone(),
            SettingsKind::Variables,
            token(cancel),
        )
        .await
    }

    // The server's status counters, read on an editor session of its own.
    pub async fn server_status(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<ServerSettingInfo>, CoreError> {
        read(
            self.session().clone(),
            self.tasks().clone(),
            SettingsKind::Status,
            token(cancel),
        )
        .await
    }
}

async fn read(
    session: Arc<Session>,
    tasks: Tasks,
    kind: SettingsKind,
    cancel: tokio_util::sync::CancellationToken,
) -> Result<Vec<ServerSettingInfo>, CoreError> {
    on_runtime(&tasks, async move {
        let dialect = session.current_dialect().ok_or_else(no_connection)?;
        let settings = dialect.settings().ok_or_else(|| unsupported(kind))?;
        let statement = match kind {
            SettingsKind::Variables => settings.variables_sql(),
            SettingsKind::Status => settings.status_sql(),
        }
        .ok_or_else(|| unsupported(kind))?;
        let names = match kind {
            SettingsKind::Variables => settings.variables_names(),
            SettingsKind::Status => settings.status_names(),
        };
        let editor = editor_in(&session, None, &cancel).await?;
        let collected = Arc::new(std::sync::Mutex::new(Settings::default()));
        let sink = Read::new(collected.clone(), names);
        let ran = editor
            .run(
                UserSql::new(statement),
                RunOptions::new(cancel.child_token()).with_row_limit(RowLimit::LARGEST),
                Box::new(sink),
            )
            .await;
        editor.close().await;
        let summary = ran.map_err(CoreError::from)?;
        match summary.end {
            RunEnd::Completed => {}
            RunEnd::Failed(error) => return Err(CoreError::from(error)),
            RunEnd::Cancelled => return Err(CoreError::Cancelled),
            RunEnd::TimedOut { .. } => {
                return Err(CoreError::failed(
                    "driver.timeout",
                    "the statement ran past its deadline",
                ));
            }
        }
        let seen = collected
            .lock()
            .map_err(|_| CoreError::failed("settings.unreadable", "the settings read was lost"))?
            .clone();
        if !seen.started || seen.columns.is_none() {
            return Err(unreadable());
        }
        Ok(seen.rows.into_iter().map(ServerSettingInfo::from).collect())
    })
    .await
}

/// The rows one settings read answered, shared with the caller since the
/// run owns the sink.
#[derive(Default, Clone)]
struct Settings {
    started: bool,
    columns: Option<ServerSettingColumns>,
    rows: Vec<ServerSetting>,
}

struct Read {
    seen: Arc<std::sync::Mutex<Settings>>,
    names: ServerSettingNames,
}

impl Read {
    fn new(seen: Arc<std::sync::Mutex<Settings>>, names: ServerSettingNames) -> Self {
        Self { seen, names }
    }
}

#[async_trait]
impl ResultSink for Read {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let Ok(mut seen) = self.seen.lock() else {
            return SinkFlow::ConsumerGone;
        };
        match event {
            ResultEvent::ResultSetStarted { columns } => {
                seen.started = true;
                seen.columns = ServerSettingColumns::named(&columns, &self.names);
            }
            ResultEvent::Rows(batch) => {
                let Some(columns) = seen.columns.clone() else {
                    return SinkFlow::Continue;
                };
                for row in 0..batch.len() {
                    if let Some(setting) = setting_at(&batch, row, &columns) {
                        seen.rows.push(setting);
                    }
                }
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}
