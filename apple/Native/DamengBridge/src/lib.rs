// Safety contracts for the exported C ABI are documented in CDameng.h, next to
// the declarations consumed by Swift.
#![allow(clippy::missing_safety_doc)]

mod tls;

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::slice;
use std::str;
use std::sync::Arc;
use std::time::Duration;

use core_foundation::array::CFArrayRef;
use core_foundation::base::TCFType;
use dameng::{Canceller, Cell, Client, Column, ConnectOptions, MessageLanguage, Outcome, Param, TlsMode, TlsRefusal};
use security_framework::identity::SecIdentity;

const MAX_HOST_BYTES: usize = 1_024;
const MAX_CREDENTIAL_BYTES: usize = 4_096;
const MAX_SQL_BYTES: usize = 16 * 1_024 * 1_024;

pub struct TpDmConnection {
    client: Client,
    // Read by tp_dm_cancel from another thread while a call holds `client`.
    canceller: Canceller,
}

pub struct TpDmError {
    message: Vec<u8>,
    code: i32,
    cancelled: bool,
    timed_out: bool,
    connection_lost: bool,
    tls_refusal: i32,
}

pub struct TpDmResult {
    columns: Vec<Column>,
    rows: Vec<Vec<Cell>>,
    rows_affected: u64,
    execution_time_seconds: f64,
    is_truncated: bool,
    warning_code: i32,
    output: Vec<String>,
}

impl TpDmResult {
    fn from_outcome(outcome: Outcome) -> Self {
        TpDmResult {
            columns: outcome.columns,
            rows: outcome.rows,
            rows_affected: outcome.rows_affected,
            execution_time_seconds: outcome.elapsed.as_secs_f64(),
            is_truncated: outcome.truncated,
            warning_code: outcome.warning_code,
            output: outcome.output,
        }
    }
}

#[repr(C)]
pub struct TpDmConnectOptions {
    host: *const u8,
    host_length: usize,
    port: u16,
    username: *const u8,
    username_length: usize,
    password: *const u8,
    password_length: usize,
    connect_timeout_millis: u64,
    message_language: i32,
    session_time_zone_minutes: i32,
    tls_mode: i32,
    tls_server_name: *const u8,
    tls_server_name_length: usize,
    tls_anchor_certificates: CFArrayRef,
    tls_client_identity: <SecIdentity as TCFType>::Ref,
    tls_client_certificate_chain: CFArrayRef,
}

#[repr(C)]
pub struct TpDmParam {
    kind: i32,
    bytes: *const u8,
    length: usize,
}

const PARAM_NULL: i32 = 0;
const PARAM_TEXT: i32 = 1;
const PARAM_BYTES: i32 = 2;

pub type TpDmBatchCallback = Option<unsafe extern "C" fn(*mut c_void, *const TpDmResult) -> bool>;

fn store_error(error_out: *mut *mut TpDmError, error: TpDmError) {
    if error_out.is_null() {
        return;
    }
    unsafe {
        *error_out = Box::into_raw(Box::new(error));
    }
}

fn set_error(error_out: *mut *mut TpDmError, message: impl Into<String>) {
    store_error(
        error_out,
        TpDmError {
            message: message.into().into_bytes(),
            code: 0,
            cancelled: false,
            timed_out: false,
            connection_lost: false,
            tls_refusal: 0,
        },
    );
}

fn set_driver_error(error_out: *mut *mut TpDmError, error: dameng::Error) {
    let tls_refusal = match error.tls_refusal {
        TlsRefusal::None => 0,
        TlsRefusal::ServerHasNoTls => 1,
        TlsRefusal::ServerRequiresTls => 2,
        TlsRefusal::AuthenticationOnly => 3,
        TlsRefusal::UnsupportedEncryption => 4,
        TlsRefusal::Certificate => 5,
    };
    store_error(
        error_out,
        TpDmError {
            message: error.message.into_bytes(),
            code: error.code,
            cancelled: error.cancelled,
            timed_out: error.timed_out,
            connection_lost: error.connection_lost,
            tls_refusal,
        },
    );
}

// A panic leaves the client in an unknown state, so it counts as a lost connection.
fn set_panic_error(error_out: *mut *mut TpDmError, payload: Box<dyn std::any::Any + Send>) {
    let message = if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else {
        "Dameng transport panicked".to_string()
    };
    store_error(
        error_out,
        TpDmError {
            message: message.into_bytes(),
            code: 0,
            cancelled: false,
            timed_out: false,
            connection_lost: true,
            tls_refusal: 0,
        },
    );
}

fn clear_error(error_out: *mut *mut TpDmError) {
    if !error_out.is_null() {
        unsafe {
            *error_out = ptr::null_mut();
        }
    }
}

unsafe fn bytes<'a>(pointer: *const u8, length: usize) -> &'a [u8] {
    if pointer.is_null() || length == 0 {
        &[]
    } else {
        slice::from_raw_parts(pointer, length)
    }
}

unsafe fn text(pointer: *const u8, length: usize, maximum: usize, field: &str) -> Result<String, String> {
    if length > maximum || (pointer.is_null() && length > 0) {
        return Err(format!("{field} length is invalid"));
    }
    str::from_utf8(bytes(pointer, length))
        .map(str::to_owned)
        .map_err(|_| format!("{field} is not valid UTF-8"))
}

unsafe fn connect_options(options: &TpDmConnectOptions) -> Result<ConnectOptions, String> {
    if options.port == 0 {
        return Err("port must be greater than zero".into());
    }
    if options.connect_timeout_millis == 0 {
        return Err("connect timeout must be greater than zero".into());
    }
    let host = text(options.host, options.host_length, MAX_HOST_BYTES, "host")?;
    if host.is_empty() {
        return Err("host is missing".into());
    }
    let user = text(
        options.username,
        options.username_length,
        MAX_CREDENTIAL_BYTES,
        "username",
    )?;
    if user.is_empty() {
        return Err("username is missing".into());
    }
    let password = text(
        options.password,
        options.password_length,
        MAX_CREDENTIAL_BYTES,
        "password",
    )?;
    let language = match options.message_language {
        0 => MessageLanguage::Chinese,
        1 => MessageLanguage::English,
        other => return Err(format!("message language {other} is unknown")),
    };
    let tls_mode = match options.tls_mode {
        0 => TlsMode::Disabled,
        1 => TlsMode::Preferred,
        2 => TlsMode::Required,
        3 => TlsMode::VerifyCa,
        4 => TlsMode::VerifyIdentity,
        other => return Err(format!("TLS mode {other} is unknown")),
    };
    let server_name = text(
        options.tls_server_name,
        options.tls_server_name_length,
        MAX_HOST_BYTES,
        "TLS server name",
    )?;
    let session_time_zone_minutes = i16::try_from(options.session_time_zone_minutes)
        .map_err(|_| "session time zone is out of range".to_string())?;
    let anchors = tls::certificates(options.tls_anchor_certificates, "tls_anchor_certificates")?;
    let chain = tls::certificates(options.tls_client_certificate_chain, "tls_client_certificate_chain")?;
    let identity = if options.tls_client_identity.is_null() {
        None
    } else {
        let identity = SecIdentity::wrap_under_get_rule(options.tls_client_identity);
        if identity.as_CFType().type_of() != SecIdentity::type_id() {
            return Err("tls_client_identity is not an identity".into());
        }
        Some(identity)
    };
    Ok(ConnectOptions {
        host,
        port: options.port,
        user,
        password,
        connect_timeout: Duration::from_millis(options.connect_timeout_millis),
        language,
        session_time_zone_minutes,
        tls_mode,
        tls: Some(Arc::new(tls::SecureTransport::new(
            tls_mode,
            (!server_name.is_empty()).then_some(server_name),
            anchors,
            identity,
            chain,
        ))),
        app_name: "TablePro".into(),
    })
}

unsafe fn params(params: *const TpDmParam, count: usize) -> Result<Vec<Param>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if params.is_null() {
        return Err("parameters are missing".into());
    }
    slice::from_raw_parts(params, count)
        .iter()
        .enumerate()
        .map(|(index, param)| {
            if param.bytes.is_null() && param.length > 0 {
                return Err(format!("parameter {} has no bytes", index + 1));
            }
            let raw = bytes(param.bytes, param.length);
            let text = || str::from_utf8(raw).map_err(|_| format!("parameter {} is not valid UTF-8", index + 1));
            Ok(match param.kind {
                PARAM_NULL => Param::Null,
                PARAM_TEXT => Param::Text(text()?.to_owned()),
                PARAM_BYTES => Param::Bytes(raw.to_vec()),
                other => return Err(format!("parameter {} has unknown kind {other}", index + 1)),
            })
        })
        .collect()
}

unsafe fn statement_sql(sql: *const u8, length: usize) -> Result<String, String> {
    let sql = text(sql, length, MAX_SQL_BYTES, "query")?;
    if sql.is_empty() {
        return Err("query length is invalid".into());
    }
    Ok(sql)
}

enum Failure {
    Input(String),
    Driver(dameng::Error),
}

fn report<T>(error_out: *mut *mut TpDmError, operation: std::thread::Result<Result<T, Failure>>) -> Option<T> {
    match operation {
        Ok(Ok(value)) => Some(value),
        Ok(Err(Failure::Input(message))) => {
            set_error(error_out, message);
            None
        }
        Ok(Err(Failure::Driver(error))) => {
            set_driver_error(error_out, error);
            None
        }
        Err(payload) => {
            set_panic_error(error_out, payload);
            None
        }
    }
}

// Borrows the client field only, so tp_dm_cancel can read `canceller` meanwhile.
unsafe fn client<'a>(connection: *mut TpDmConnection) -> Option<&'a mut Client> {
    if connection.is_null() {
        None
    } else {
        Some(&mut *ptr::addr_of_mut!((*connection).client))
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_connect(
    options: *const TpDmConnectOptions,
    error_out: *mut *mut TpDmError,
) -> *mut TpDmConnection {
    clear_error(error_out);
    let operation = catch_unwind(AssertUnwindSafe(|| {
        let options = options.as_ref().ok_or(Failure::Input("options are missing".into()))?;
        let options = connect_options(options).map_err(Failure::Input)?;
        let client = Client::connect(options).map_err(Failure::Driver)?;
        let canceller = client.canceller();
        Ok(TpDmConnection { client, canceller })
    }));
    report(error_out, operation).map_or(ptr::null_mut(), |connection| Box::into_raw(Box::new(connection)))
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_disconnect(connection: *mut TpDmConnection) {
    if connection.is_null() {
        return;
    }
    let TpDmConnection { client, .. } = *Box::from_raw(connection);
    let _ = catch_unwind(AssertUnwindSafe(move || client.close()));
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_execute(
    connection: *mut TpDmConnection,
    sql: *const u8,
    sql_length: usize,
    params_pointer: *const TpDmParam,
    param_count: usize,
    row_cap: usize,
    byte_limit: usize,
    timeout_seconds: u32,
    error_out: *mut *mut TpDmError,
) -> *mut TpDmResult {
    clear_error(error_out);
    let operation = catch_unwind(AssertUnwindSafe(|| {
        let client = client(connection).ok_or(Failure::Input("connection is missing".into()))?;
        let sql = statement_sql(sql, sql_length).map_err(Failure::Input)?;
        let params = params(params_pointer, param_count).map_err(Failure::Input)?;
        client
            .execute(
                &sql,
                &params,
                row_cap,
                (byte_limit > 0).then_some(byte_limit),
                timeout_seconds,
            )
            .map(TpDmResult::from_outcome)
            .map_err(Failure::Driver)
    }));
    report(error_out, operation).map_or(ptr::null_mut(), |result| Box::into_raw(Box::new(result)))
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_stream(
    connection: *mut TpDmConnection,
    sql: *const u8,
    sql_length: usize,
    params_pointer: *const TpDmParam,
    param_count: usize,
    batch_rows: usize,
    batch_bytes: usize,
    timeout_seconds: u32,
    context: *mut c_void,
    on_batch: TpDmBatchCallback,
    error_out: *mut *mut TpDmError,
) -> *mut TpDmResult {
    clear_error(error_out);
    let operation = catch_unwind(AssertUnwindSafe(|| {
        let client = client(connection).ok_or(Failure::Input("connection is missing".into()))?;
        let on_batch = on_batch.ok_or(Failure::Input("batch callback is missing".into()))?;
        let sql = statement_sql(sql, sql_length).map_err(Failure::Input)?;
        let params = params(params_pointer, param_count).map_err(Failure::Input)?;
        let mut deliver = |columns: &[Column], rows: &[Vec<Cell>]| {
            let batch = TpDmResult {
                columns: columns.to_vec(),
                rows: rows.to_vec(),
                rows_affected: rows.len() as u64,
                execution_time_seconds: 0.0,
                is_truncated: false,
                warning_code: 0,
                output: Vec::new(),
            };
            on_batch(context, &batch)
        };
        let mut outcome = client
            .stream(&sql, &params, batch_rows, batch_bytes, timeout_seconds, &mut deliver)
            .map_err(Failure::Driver)?;
        outcome.columns.clear();
        Ok(TpDmResult::from_outcome(outcome))
    }));
    report(error_out, operation).map_or(ptr::null_mut(), |result| Box::into_raw(Box::new(result)))
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_cancel(connection: *const TpDmConnection) {
    if connection.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| (*ptr::addr_of!((*connection).canceller)).cancel()));
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_cancel_reset(connection: *const TpDmConnection) {
    if connection.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| (*ptr::addr_of!((*connection).canceller)).reset()));
}

unsafe fn run(
    connection: *mut TpDmConnection,
    error_out: *mut *mut TpDmError,
    operation: impl FnOnce(&mut Client) -> Result<(), dameng::Error>,
) -> bool {
    clear_error(error_out);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let client = client(connection).ok_or(Failure::Input("connection is missing".into()))?;
        operation(client).map_err(Failure::Driver)
    }));
    report(error_out, outcome).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_begin(connection: *mut TpDmConnection, error_out: *mut *mut TpDmError) -> bool {
    run(connection, error_out, Client::begin)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_commit(connection: *mut TpDmConnection, error_out: *mut *mut TpDmError) -> bool {
    run(connection, error_out, Client::commit)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_rollback(connection: *mut TpDmConnection, error_out: *mut *mut TpDmError) -> bool {
    run(connection, error_out, Client::rollback)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_ping(connection: *mut TpDmConnection, error_out: *mut *mut TpDmError) -> bool {
    run(connection, error_out, Client::ping)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_free(result: *mut TpDmResult) {
    if !result.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(result))));
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_free(error: *mut TpDmError) {
    if !error.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(error))));
    }
}

unsafe fn out_bytes(value: &[u8], length_out: *mut usize) -> *const u8 {
    if !length_out.is_null() {
        *length_out = value.len();
    }
    value.as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_message(error: *const TpDmError, length_out: *mut usize) -> *const u8 {
    match error.as_ref() {
        Some(error) => out_bytes(&error.message, length_out),
        None => ptr::null(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_code(error: *const TpDmError) -> i32 {
    error.as_ref().map_or(0, |error| error.code)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_is_cancellation(error: *const TpDmError) -> bool {
    error.as_ref().is_some_and(|error| error.cancelled)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_is_timeout(error: *const TpDmError) -> bool {
    error.as_ref().is_some_and(|error| error.timed_out)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_is_connection_lost(error: *const TpDmError) -> bool {
    error.as_ref().is_some_and(|error| error.connection_lost)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_error_tls_refusal(error: *const TpDmError) -> i32 {
    error.as_ref().map_or(0, |error| error.tls_refusal)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_column_count(result: *const TpDmResult) -> usize {
    result.as_ref().map_or(0, |result| result.columns.len())
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_row_count(result: *const TpDmResult) -> usize {
    result.as_ref().map_or(0, |result| result.rows.len())
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_rows_affected(result: *const TpDmResult) -> u64 {
    result.as_ref().map_or(0, |result| result.rows_affected)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_execution_time(result: *const TpDmResult) -> f64 {
    result.as_ref().map_or(0.0, |result| result.execution_time_seconds)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_is_truncated(result: *const TpDmResult) -> bool {
    result.as_ref().is_some_and(|result| result.is_truncated)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_warning_code(result: *const TpDmResult) -> i32 {
    result.as_ref().map_or(0, |result| result.warning_code)
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_column_name(
    result: *const TpDmResult,
    column_index: usize,
    length_out: *mut usize,
) -> *const u8 {
    match result.as_ref().and_then(|result| result.columns.get(column_index)) {
        Some(column) => out_bytes(column.name.as_bytes(), length_out),
        None => ptr::null(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_column_type(
    result: *const TpDmResult,
    column_index: usize,
    length_out: *mut usize,
) -> *const u8 {
    match result.as_ref().and_then(|result| result.columns.get(column_index)) {
        Some(column) => out_bytes(column.type_name.as_bytes(), length_out),
        None => ptr::null(),
    }
}

unsafe fn cell<'a>(result: *const TpDmResult, row_index: usize, column_index: usize) -> Option<&'a Cell> {
    result
        .as_ref()
        .and_then(|result| result.rows.get(row_index))
        .and_then(|row| row.get(column_index))
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_cell_kind(
    result: *const TpDmResult,
    row_index: usize,
    column_index: usize,
) -> i32 {
    match cell(result, row_index, column_index) {
        None => -1,
        Some(Cell::Null) => 0,
        Some(Cell::Text(_)) => 1,
        Some(Cell::Bytes(_)) => 2,
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_cell_bytes(
    result: *const TpDmResult,
    row_index: usize,
    column_index: usize,
    length_out: *mut usize,
) -> *const u8 {
    match cell(result, row_index, column_index) {
        Some(Cell::Text(value)) => out_bytes(value.as_bytes(), length_out),
        Some(Cell::Bytes(value)) => out_bytes(value, length_out),
        _ => ptr::null(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_output_line_count(result: *const TpDmResult) -> usize {
    result.as_ref().map_or(0, |result| result.output.len())
}

#[no_mangle]
pub unsafe extern "C" fn tp_dm_result_output_line(
    result: *const TpDmResult,
    line_index: usize,
    length_out: *mut usize,
) -> *const u8 {
    match result.as_ref().and_then(|result| result.output.get(line_index)) {
        Some(line) => out_bytes(line.as_bytes(), length_out),
        None => ptr::null(),
    }
}
