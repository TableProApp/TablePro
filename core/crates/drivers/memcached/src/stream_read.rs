use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ReadStatement, ResultSink, SinkFlow, StopRequest, StreamSummary, UnsupportedFeature,
};

use crate::calls::OwnLink;
use crate::command::{EditorUse, command_access, editor_use, split_commands};
use crate::errors::invalid_arguments;
use crate::link::{UNBOUNDED_LINES, send_stoppable};
use crate::protocol::Command;
use crate::reply_rows::{emit, table_of};

/// Every row of what the commands of `read` reply, for an export, on a
/// link of its own. Memcached has no read-only session, so a command
/// that is not a read is refused before anything is sent.
pub(crate) async fn stream(
    own: &mut OwnLink,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
    stop: &StopRequest,
) -> Result<StreamSummary, DriverError> {
    let ReadStatement::User(text) = read else {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        });
    };
    let mut commands = Vec::new();
    for lexed in split_commands(text.as_str()) {
        let arguments = lexed.values.map_err(invalid_arguments)?;
        if let EditorUse::Refused(command) = editor_use(&arguments) {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::EditorCommand { command },
            });
        }
        if command_access(&arguments) != StatementAccess::Read {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        commands.push(crate::command::parse(&arguments).map_err(crate::errors::command_error)?);
    }
    let link = own.link().await?;
    let mut rows = 0;
    for command in commands {
        let with_cas = matches!(
            command,
            Command::Get { with_cas: true, .. } | Command::GetAndTouch { with_cas: true, .. }
        );
        let reply = send_stoppable(link, &command, UNBOUNDED_LINES, stop).await?;
        let table = table_of(reply, with_cas);
        rows += table.rows.len() as u64;
        if emit(&mut *sink, table, None).await == SinkFlow::ConsumerGone {
            return Err(DriverError::Cancelled);
        }
    }
    Ok(StreamSummary::new(rows))
}
