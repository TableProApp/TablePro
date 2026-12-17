use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;
use tablepro_core::{DriverError, QueryResult};
use tablepro_process::{Inherit, Program, ProgramError, tokio_command};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio_util::sync::CancellationToken;

const PROTOCOL_VERSION: u64 = 2;
const MAX_REPLY_BODY_LENGTH: u32 = i32::MAX as u32;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub schema: String,
    pub tls_mode: String,
    pub tls_server_name: String,
    pub ca_certificate_path: String,
    pub client_certificate_path: String,
    pub client_key_path: String,
    pub connect_timeout_seconds: f64,
}

pub(crate) struct HanaClient {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    session: u64,
    next_frame: u64,
    next_operation: u64,
    pub server_version: String,
    pub current_schema: String,
}

#[derive(Deserialize)]
struct Greeting {
    protocol: u64,
}
#[derive(Deserialize)]
struct Opened {
    session: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connected {
    server_version: String,
    current_schema: String,
}

#[derive(Serialize)]
struct EmptyRequest {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteRequest<'a> {
    sql: &'a str,
    parameters: Option<()>,
    row_cap: u64,
    timeout_seconds: u64,
}

#[derive(Serialize)]
struct OperationRequest<'a, T> {
    session: u64,
    operation: u64,
    request: &'a T,
}

#[derive(Serialize)]
struct OperationControl {
    session: u64,
    operation: u64,
}
#[derive(Deserialize)]
struct Failure {
    kind: String,
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HanaEnvelope {
    pub columns: Vec<String>,
    pub column_type_names: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub rows_affected: i64,
    pub has_result_set: bool,
    #[serde(default)]
    pub is_truncated: bool,
}

impl HanaEnvelope {
    pub fn into_query_result(self) -> QueryResult {
        let columns = self
            .columns
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                ResultColumn::new(
                    name,
                    ColumnType::untyped_text(self.column_type_names.get(index).cloned().unwrap_or_default()),
                )
            })
            .collect::<Vec<_>>();
        let rows = self
            .rows
            .into_iter()
            .map(|row| row.into_iter().map(cell).collect())
            .collect();
        QueryResult::new(columns, rows).truncated(self.is_truncated)
    }
}

pub(crate) fn cell(value: serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::String(text) => Value::Text(text),
        serde_json::Value::Object(mut object) => object
            .remove("bytes")
            .and_then(|v| v.as_str().map(str::to_owned))
            .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v).ok())
            .map_or(Value::Null, Value::Bytes),
        other => Value::Text(other.to_string()),
    }
}

impl HanaClient {
    pub async fn connect(config: ConnectConfig) -> Result<Self, DriverError> {
        let helper = Program::absolute(helper_path()?).map_err(launch_error)?;
        let mut child = tokio_command(&helper, Inherit::All)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(io_error)?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| DriverError::Protocol("HANA helper stdin is unavailable".to_owned()))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| DriverError::Protocol("HANA helper stdout is unavailable".to_owned()))?;
        let mut client = Self {
            child,
            input,
            output: BufReader::new(output),
            session: 0,
            next_frame: 1,
            next_operation: 1,
            server_version: String::new(),
            current_schema: String::new(),
        };
        let (id, code, body) = client.read_frame().await?;
        let greeting: Greeting = serde_json::from_slice(&body).map_err(json_error)?;
        if id != 0 || code != 0 || greeting.protocol != PROTOCOL_VERSION {
            return Err(DriverError::Protocol("incompatible HANA helper handshake".to_owned()));
        }
        let opened: Opened = client.call(1, &config).await?;
        client.session = opened.session;
        let connected: Connected = client.operation(2, &EmptyRequest {}).await?;
        client.server_version = connected.server_version;
        client.current_schema = connected.current_schema;
        Ok(client)
    }

    pub async fn execute(
        &mut self,
        sql: &str,
        row_cap: u64,
        timeout: u64,
        cancel: &CancellationToken,
    ) -> Result<HanaEnvelope, DriverError> {
        let request = ExecuteRequest {
            sql,
            parameters: None,
            row_cap: row_cap.min(i32::MAX as u64),
            timeout_seconds: timeout.min(i32::MAX as u64),
        };
        self.cancellable_operation(3, &request, cancel).await
    }

    pub async fn ping(&mut self, cancel: &CancellationToken) -> Result<(), DriverError> {
        let _: serde_json::Value = self.cancellable_operation(5, &EmptyRequest {}, cancel).await?;
        Ok(())
    }

    pub async fn close(&mut self) {
        let _ = self.input.shutdown().await;
        // The helper exits on stdin EOF, but never block the connection
        // mutex on a wedged child: kill it if the wait runs long.
        if tokio::time::timeout(CLOSE_TIMEOUT, self.child.wait()).await.is_err() {
            let _ = self.child.start_kill();
        }
    }

    async fn operation<T: for<'de> Deserialize<'de>>(
        &mut self,
        opcode: u8,
        request: &impl Serialize,
    ) -> Result<T, DriverError> {
        let operation = self.next_operation;
        self.next_operation += 1;
        let body = OperationRequest {
            session: self.session,
            operation,
            request,
        };
        self.call(opcode, &body).await
    }

    async fn cancellable_operation<T: for<'de> Deserialize<'de>>(
        &mut self,
        opcode: u8,
        request: &impl Serialize,
        cancel: &CancellationToken,
    ) -> Result<T, DriverError> {
        let operation = self.next_operation;
        self.next_operation += 1;
        let body = OperationRequest {
            session: self.session,
            operation,
            request,
        };
        let id = write_frame(&mut self.input, self.next_frame, opcode, &body).await?;
        self.next_frame += 1;

        tokio::select! {
            biased;
            () = cancel.cancelled() => {
                let control = OperationControl { session: self.session, operation };
                let _ = write_frame(&mut self.input, self.next_frame, 6, &control).await?;
                self.next_frame += 1;
                let _ = read_reply::<T>(&mut self.output, id).await;
                Err(DriverError::Cancelled)
            }
            result = read_reply(&mut self.output, id) => result,
        }
    }

    async fn call<T: for<'de> Deserialize<'de>>(
        &mut self,
        opcode: u8,
        body: &impl Serialize,
    ) -> Result<T, DriverError> {
        let id = write_frame(&mut self.input, self.next_frame, opcode, body).await?;
        self.next_frame += 1;
        read_reply(&mut self.output, id).await
    }

    async fn read_frame(&mut self) -> Result<(u64, u8, Vec<u8>), DriverError> {
        let length = self.output.read_u32().await.map_err(io_error)?;
        if length > MAX_REPLY_BODY_LENGTH {
            return Err(DriverError::Protocol(format!(
                "HANA helper reply is too large: {length} bytes"
            )));
        }
        let id = self.output.read_u64().await.map_err(io_error)?;
        let code = self.output.read_u8().await.map_err(io_error)?;
        let mut body = vec![0; length as usize];
        self.output.read_exact(&mut body).await.map_err(io_error)?;
        Ok((id, code, body))
    }
}

async fn write_frame(
    input: &mut (impl AsyncWrite + Unpin),
    id: u64,
    opcode: u8,
    body: &impl Serialize,
) -> Result<u64, DriverError> {
    let body = serde_json::to_vec(body).map_err(json_error)?;
    let length =
        u32::try_from(body.len()).map_err(|_| DriverError::Protocol("HANA helper request is too large".to_owned()))?;
    input.write_u32(length).await.map_err(io_error)?;
    input.write_u64(id).await.map_err(io_error)?;
    input.write_u8(opcode).await.map_err(io_error)?;
    input.write_all(&body).await.map_err(io_error)?;
    input.flush().await.map_err(io_error)?;
    Ok(id)
}

async fn read_reply<T: for<'de> Deserialize<'de>>(
    output: &mut (impl AsyncRead + Unpin),
    expected_id: u64,
) -> Result<T, DriverError> {
    let length = output.read_u32().await.map_err(io_error)?;
    if length > MAX_REPLY_BODY_LENGTH {
        return Err(DriverError::Protocol(format!(
            "HANA helper reply is too large: {length} bytes"
        )));
    }
    let reply_id = output.read_u64().await.map_err(io_error)?;
    let status = output.read_u8().await.map_err(io_error)?;
    let mut reply = vec![0; length as usize];
    output.read_exact(&mut reply).await.map_err(io_error)?;
    if reply_id != expected_id {
        return Err(DriverError::Protocol(format!(
            "unexpected HANA helper reply {reply_id}"
        )));
    }
    if status == 1 {
        let failure: Failure = serde_json::from_slice(&reply).map_err(json_error)?;
        return Err(DriverError::Protocol(format!(
            "HANA {} error {}: {}",
            failure.kind, failure.code, failure.message
        )));
    }
    if status != 0 {
        return Err(DriverError::Protocol(format!("unknown HANA helper status {status}")));
    }
    serde_json::from_slice(&reply).map_err(json_error)
}

fn helper_path() -> Result<PathBuf, DriverError> {
    if let Some(path) = std::env::var_os("TABLEPRO_HANA_HELPER") {
        return Ok(path.into());
    }
    let mut path = std::env::current_exe().map_err(io_error)?;
    path.set_file_name(if cfg!(windows) {
        "tablepro-hana-helper.exe"
    } else {
        "tablepro-hana-helper"
    });
    Ok(path)
}
fn io_error(error: std::io::Error) -> DriverError {
    DriverError::Protocol(format!("HANA helper I/O: {error}"))
}
fn launch_error(error: ProgramError) -> DriverError {
    DriverError::Protocol(format!("HANA helper launch: {error}"))
}
fn json_error(error: serde_json::Error) -> DriverError {
    DriverError::Protocol(format!("HANA helper JSON: {error}"))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    use super::*;

    #[test]
    fn cell_decodes_helper_values() {
        assert_eq!(cell(serde_json::Value::Null), Value::Null);
        assert_eq!(
            cell(serde_json::Value::String("hello".to_owned())),
            Value::Text("hello".to_owned())
        );
        assert_eq!(
            cell(serde_json::from_str(r#"{"bytes":"AAEC"}"#).unwrap()),
            Value::Bytes(vec![0, 1, 2])
        );
        assert_eq!(cell(serde_json::Value::from(42)), Value::Text("42".to_owned()));
    }

    #[tokio::test]
    async fn frame_round_trip_uses_expected_header_and_body() {
        let (mut writer, mut reader) = duplex(256);
        let body = ExecuteRequest {
            sql: "SELECT 1 FROM DUMMY",
            parameters: None,
            row_cap: 10,
            timeout_seconds: 5,
        };

        assert_eq!(write_frame(&mut writer, 7, 3, &body).await.unwrap(), 7);
        let length = reader.read_u32().await.unwrap();
        assert_eq!(reader.read_u64().await.unwrap(), 7);
        assert_eq!(reader.read_u8().await.unwrap(), 3);
        let mut encoded = vec![0; length as usize];
        reader.read_exact(&mut encoded).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&encoded).unwrap(),
            serde_json::from_str::<serde_json::Value>(
                r#"{"sql":"SELECT 1 FROM DUMMY","parameters":null,"rowCap":10,"timeoutSeconds":5}"#
            )
            .unwrap()
        );
    }

    #[tokio::test]
    async fn reply_rejects_an_unexpected_frame_id() {
        let (mut writer, mut reader) = duplex(128);
        let reply = br#"{"ok":true}"#.to_vec();
        writer.write_u32(reply.len() as u32).await.unwrap();
        writer.write_u64(9).await.unwrap();
        writer.write_u8(0).await.unwrap();
        writer.write_all(&reply).await.unwrap();

        let error = read_reply::<serde_json::Value>(&mut reader, 8).await.unwrap_err();
        assert!(error.to_string().contains("unexpected HANA helper reply 9"));
    }
}
