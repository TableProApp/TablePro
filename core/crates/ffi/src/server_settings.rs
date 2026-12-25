//! The server's variables and status counters through the FFI. Each list is read on an editor session of its own, which
//! sends MySQL's `SHOW` as typed: the pool prepares every statement, and which `SHOW` a server prepares depends on its
//! release.

use std::sync::Arc;

use tablepro_core::RunEnd;
use tablepro_core::server_settings::{ServerSetting, SettingMeasure, SettingText, read_settings};
use tablepro_session::Session;
use tablepro_session::editor_read::answer;
use tablepro_session::runtime::Tasks;
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::runtime::on_runtime;
use crate::session::{DatabaseSession, editor_in};

/// `App` is a key for words the core would otherwise write in English, which the app words from its own strings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ServerSettingText {
    Server { text: String },
    App { key: String },
}

impl From<SettingText> for ServerSettingText {
    fn from(text: SettingText) -> Self {
        match text {
            SettingText::Server(text) => Self::Server { text },
            SettingText::App(key) => Self::App { key },
        }
    }
}

/// `Total` is a count the server has added to since it started, which a counter named per second can hold in place of
/// its rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerSettingMeasureTag {
    Value,
    Total,
}

impl From<SettingMeasure> for ServerSettingMeasureTag {
    fn from(measure: SettingMeasure) -> Self {
        match measure {
            SettingMeasure::Value => Self::Value,
            SettingMeasure::Total => Self::Total,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerSettingInfo {
    pub name: String,
    pub value: Option<String>,
    pub unit: Option<String>,
    pub category: Option<ServerSettingText>,
    pub description: Option<ServerSettingText>,
    pub measure: ServerSettingMeasureTag,
}

impl From<ServerSetting> for ServerSettingInfo {
    fn from(setting: ServerSetting) -> Self {
        Self {
            name: setting.name,
            value: setting.value,
            unit: setting.unit,
            category: setting.category.map(Into::into),
            description: setting.description.map(Into::into),
            measure: setting.measure.into(),
        }
    }
}

/// The lists this engine can read, so the app offers no empty one.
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
    cancel: CancellationToken,
) -> Result<Vec<ServerSettingInfo>, CoreError> {
    on_runtime(&tasks, async move {
        let dialect = session.current_dialect().ok_or_else(no_connection)?;
        let settings = dialect.settings().ok_or_else(|| unsupported(kind))?;
        let (statement, names) = match kind {
            SettingsKind::Variables => (settings.variables_sql(), settings.variables_names()),
            SettingsKind::Status => (settings.status_sql(), settings.status_names()),
        };
        let statement = statement.ok_or_else(|| unsupported(kind))?;
        let editor = editor_in(&session, None, &cancel).await?;
        let (ran, result) = answer(&*editor, statement, &cancel).await;
        editor.close().await;
        match ran? {
            RunEnd::Completed => {}
            RunEnd::Failed(error) => return Err(error.into()),
            RunEnd::Cancelled => return Err(CoreError::Cancelled),
            RunEnd::TimedOut { .. } => {
                return Err(CoreError::failed(
                    "driver.timeout",
                    "the statement ran past its deadline",
                ));
            }
        }
        let read = read_settings(&result, &names).ok_or_else(unreadable)?;
        Ok(read.into_iter().map(ServerSettingInfo::from).collect())
    })
    .await
}

#[cfg(test)]
#[cfg(feature = "engines")]
#[path = "server_settings_tests.rs"]
mod tests;
