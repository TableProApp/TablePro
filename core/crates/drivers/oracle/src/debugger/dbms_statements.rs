//! What each DBMS_DEBUG session runs. The target runs the routine and the supervisor drives it. The package's records
//! cannot be bound, so every answer comes back as a payload.

use std::time::Duration;

use tablepro_core::debug::{DebugError, DebugValue};

use super::payload::{self, Payload};
use super::unit::{Unit, kind_in_namespace, literal, namespace};

// The package's break flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Resume {
    ToBreakpoint,
    ToNextLine,
    IntoCall,
    // The package's own comment says its names are the wrong way round: this one stops in the caller.
    OutOfCall,
    Abort,
    // Waits for the target without letting it go on.
    Synchronize,
}

impl Resume {
    fn call(self) -> String {
        let flags = match self {
            Self::ToBreakpoint => 0,
            Self::ToNextLine => 32,
            Self::IntoCall => 12,
            Self::OutOfCall => 512,
            Self::Abort => 8_192,
            Self::Synchronize => return format!("SYS.DBMS_DEBUG.SYNCHRONIZE(l_info, {INFO_FLAGS})"),
        };
        format!("SYS.DBMS_DEBUG.CONTINUE(l_info, {flags}, {INFO_FLAGS})")
    }
}

const SUCCESS: i64 = 0;
const INDEXED_TABLE: i64 = 18;
const TIMEOUT: i64 = 31;
const NULL_VALUE: i64 = 32;
const NULL_COLLECTION: i64 = 40;
// Not in the package's own list. 11.2 answers it for a string of 1,000 characters, and reads one of 500.
const TOO_LONG: i64 = 33;

const UNREAD_STATUS: i64 = -1;

const INFO_FLAGS: u32 = 2 + 4 + 8;
const ABORT_ON_TIMEOUT: u32 = 3;

// How long the target waits at a stop before it aborts itself. The supervisor pings it while a person reads, so only a
// supervisor that went away lets it run out.
const TARGET_TIMEOUT_SECONDS: u64 = 30;
pub(super) const PING_INTERVAL: Duration = Duration::from_secs(10);
// How long one wait of the supervisor lasts before it looks for a stop and for the end of the target's call. It is also
// the longest a stop's kill waits behind that wait.
pub(super) const SUPERVISOR_TIMEOUT: Duration = Duration::from_secs(1);

// How long a target that is paused gets to answer a question. An answer that comes later leaves the two out of step.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

// Through CALL, so that SYS resolves in SQL and a package of that name in the user's schema does not capture it.
pub(super) fn target_setup() -> String {
    format!(
        "DECLARE
  l_id VARCHAR2(32767);
  l_timeout BINARY_INTEGER;
BEGIN
  EXECUTE IMMEDIATE 'CALL SYS.DBMS_DEBUG.INITIALIZE(:1) INTO :2' USING :1, OUT l_id;
  EXECUTE IMMEDIATE 'CALL SYS.DBMS_DEBUG.SET_TIMEOUT_BEHAVIOUR({ABORT_ON_TIMEOUT})';
  EXECUTE IMMEDIATE 'CALL SYS.DBMS_DEBUG.SET_TIMEOUT({TARGET_TIMEOUT_SECONDS}) INTO :1' USING OUT l_timeout;
  EXECUTE IMMEDIATE 'CALL SYS.DBMS_DEBUG.DEBUG_ON()';
END;"
    )
}

// The supervisor runs nothing of the person's, so its schema can be its own, where SYS means the schema.
pub(super) const OWN_SCHEMA: &str = "BEGIN
  EXECUTE IMMEDIATE 'ALTER SESSION SET CURRENT_SCHEMA = \"' \
    || REPLACE(SYS_CONTEXT('USERENV', 'SESSION_USER'), '\"', '\"\"') || '\"';
END;";

pub(super) fn attach() -> String {
    format!(
        "DECLARE
  l_timeout BINARY_INTEGER;
BEGIN
  l_timeout := SYS.DBMS_DEBUG.SET_TIMEOUT({});
  SYS.DBMS_DEBUG.ATTACH_SESSION(:1);
END;",
        ANSWER_TIMEOUT.as_secs()
    )
}

pub(super) const DETACH: &str = "BEGIN SYS.DBMS_DEBUG.DETACH_SESSION; END;";

pub(super) const PING: &str = "BEGIN SYS.DBMS_DEBUG.PING; EXCEPTION WHEN OTHERS THEN NULL; END;";

// A stop answers the runtime record and the backtrace in one round trip. A program that ended has no backtrace, and
// asking for one raises inside the package.
pub(super) fn resume(how: Resume) -> String {
    format!(
        "DECLARE
  l_info SYS.DBMS_DEBUG.RUNTIME_INFO;
  l_trace SYS.DBMS_DEBUG.BACKTRACE_TABLE;
  l_status BINARY_INTEGER;
  l_timeout BINARY_INTEGER;
{helpers}
BEGIN
  l_timeout := SYS.DBMS_DEBUG.SET_TIMEOUT({wait});
  l_status := {call};
  l_timeout := SYS.DBMS_DEBUG.SET_TIMEOUT({answer});
  put(TO_CHAR(l_status));
  put(TO_CHAR(l_info.Terminated));
  put(TO_CHAR(l_info.Line#));
  put(TO_CHAR(l_info.Breakpoint));
  IF l_status = 0 AND NVL(l_info.Terminated, 0) = 0 THEN
    SYS.DBMS_DEBUG.PRINT_BACKTRACE(l_trace);
    put(TO_CHAR(l_trace.COUNT));
    FOR i IN 1 .. l_trace.COUNT LOOP
      put(l_trace(i).Owner);
      put(l_trace(i).Name);
      put(TO_CHAR(l_trace(i).Namespace));
      put(TO_CHAR(l_trace(i).LibunitType));
      put(TO_CHAR(l_trace(i).Line#));
      put(l_trace(i).EntrypointName);
    END LOOP;
  ELSE
    put('0');
  END IF;
{open_cursor}
END;",
        helpers = payload::declarations(),
        call = how.call(),
        wait = SUPERVISOR_TIMEOUT.as_secs(),
        answer = ANSWER_TIMEOUT.as_secs(),
        open_cursor = payload::open_cursor(),
    )
}

fn program(variable: &str, unit: &Unit) -> String {
    format!(
        "  {variable}.Namespace := {};
  {variable}.Owner := {};
  {variable}.Name := {};",
        namespace(unit.kind),
        literal(&unit.owner),
        literal(&unit.name)
    )
}

pub(super) fn set_breakpoint(unit: &Unit, line: u32) -> String {
    format!(
        "DECLARE
  l_program SYS.DBMS_DEBUG.PROGRAM_INFO;
  l_number BINARY_INTEGER;
  l_status BINARY_INTEGER;
{helpers}
BEGIN
{program}
  l_program.Line# := {line};
  l_status := SYS.DBMS_DEBUG.SET_BREAKPOINT(l_program, {line}, l_number);
  put(TO_CHAR(l_status));
  put(TO_CHAR(l_number));
{open_cursor}
END;",
        helpers = payload::declarations(),
        program = program("l_program", unit),
        open_cursor = payload::open_cursor(),
    )
}

pub(super) fn delete_breakpoints(numbers: &[i64]) -> String {
    let calls: Vec<String> = numbers
        .iter()
        .map(|number| format!("  l_status := SYS.DBMS_DEBUG.DELETE_BREAKPOINT({number});\n"))
        .collect();
    format!(
        "DECLARE\n  l_status BINARY_INTEGER;\nBEGIN\n  NULL;\n{}END;",
        calls.concat()
    )
}

// Answers from any session, attached or not, so it also places a JDWP breakpoint in a unit that has not loaded yet.
pub(super) fn line_map(unit: &Unit) -> String {
    format!(
        "DECLARE
  l_program SYS.DBMS_DEBUG.PROGRAM_INFO;
  l_max BINARY_INTEGER;
  l_entries BINARY_INTEGER;
  l_map RAW(32767);
  l_status BINARY_INTEGER;
{helpers}
BEGIN
{program}
  l_status := SYS.DBMS_DEBUG.GET_LINE_MAP(l_program, l_max, l_entries, l_map);
  put(TO_CHAR(l_status));
  put(TO_CHAR(l_max));
  FOR i IN 0 .. CEIL(NVL(SYS.UTL_RAW.LENGTH(l_map), 0) / 2000) - 1 LOOP
    put(RAWTOHEX(SYS.UTL_RAW.SUBSTR(l_map, i * 2000 + 1, LEAST(2000, SYS.UTL_RAW.LENGTH(l_map) - i * 2000))));
  END LOOP;
{open_cursor}
END;",
        helpers = payload::declarations(),
        program = program("l_program", unit),
        open_cursor = payload::open_cursor(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Scope {
    // DBMS_DEBUG's number of the frame.
    Frame(usize),
    Package(Unit),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ValueRequest {
    pub(super) name: String,
    pub(super) scope: Scope,
}

// A name comes from the unit's source, so it is bound and never becomes part of the statement.
pub(super) fn values(requests: &[ValueRequest]) -> (String, Vec<String>) {
    let reads: Vec<String> = requests
        .iter()
        .enumerate()
        .map(|(index, request)| {
            let name = index + 1;
            let (handle, scope) = match &request.scope {
                Scope::Frame(frame) => (String::new(), frame.to_string()),
                Scope::Package(unit) => (program("l_handle", unit) + "\n", "l_handle".to_owned()),
            };
            format!(
                "{handle}  l_value := NULL;
  l_status := SYS.DBMS_DEBUG.GET_VALUE(:{name}, {scope}, l_value, NULL);
  put(TO_CHAR(l_status));
  put(l_value);"
            )
        })
        .collect();
    let block = format!(
        "DECLARE
  l_handle SYS.DBMS_DEBUG.PROGRAM_INFO;
  l_value VARCHAR2(32767);
  l_status BINARY_INTEGER;
{helpers}
BEGIN
{reads}
{open_cursor}
END;",
        helpers = payload::declarations(),
        reads = reads.join("\n"),
        open_cursor = payload::open_cursor(),
    );
    (block, requests.iter().map(|request| request.name.clone()).collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TraceFrame {
    // None for the anonymous block that called the entry point.
    pub(super) unit: Option<Unit>,
    pub(super) line: Option<u32>,
    pub(super) subprogram: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Event {
    status: i64,
    terminated: bool,
    pub(super) line: Option<u32>,
    pub(super) breakpoint: Option<i64>,
    // Oldest first. GET_VALUE's number of a frame is its index here plus one.
    pub(super) backtrace: Vec<TraceFrame>,
}

impl Event {
    pub(super) fn timed_out(&self) -> bool {
        self.status == TIMEOUT
    }

    pub(super) fn is_pause(&self) -> bool {
        self.status == SUCCESS && !self.terminated
    }

    // Numbers each frame's line as its source does. `skipped` is what the server left out before it, frame by frame.
    pub(super) fn number_as_source(&mut self, skipped: &[u32]) {
        // Line 0 is no line.
        let shifted =
            |line: Option<u32>, skipped: u32| line.filter(|line| *line > 0).map(|line| line.saturating_add(skipped));
        for (frame, skipped) in self.backtrace.iter_mut().zip(skipped) {
            frame.line = shifted(frame.line, *skipped);
        }
        self.line = shifted(self.line, skipped.last().copied().unwrap_or_default());
    }

    // Called by our own block. A package's initialization can call the entry point first, one level deeper.
    pub(super) fn is_direct_call(&self) -> bool {
        self.backtrace.len() == 2
    }

    // Where the target stands, when that is in a unit with source.
    pub(super) fn location(&self) -> Option<(&Unit, u32)> {
        let top = self.backtrace.last()?;
        let line = self.line.or(top.line).filter(|line| *line > 0)?;
        Some((top.unit.as_ref()?, line))
    }

    pub(super) fn read(mut payload: Payload) -> Result<Self, DebugError> {
        let status = payload.int()?.unwrap_or(UNREAD_STATUS);
        let terminated = payload.int()?.unwrap_or_default() != 0;
        let line = line(payload.int()?);
        let breakpoint = payload.int()?;
        let mut backtrace = Vec::new();
        for _ in 0..payload.int()?.unwrap_or_default() {
            backtrace.push(TraceFrame::read(&mut payload)?);
        }
        Ok(Self {
            status,
            terminated,
            line,
            breakpoint,
            backtrace,
        })
    }
}

impl TraceFrame {
    fn read(payload: &mut Payload) -> Result<Self, DebugError> {
        let (owner, name) = (payload.next()?, payload.next()?);
        let (space, library_unit_type) = (payload.int()?, payload.int()?);
        let unit = match (owner, name, space) {
            (Some(owner), Some(name), Some(space)) if !name.is_empty() => {
                kind_in_namespace(space, library_unit_type).map(|kind| Unit::new(owner, name, kind))
            }
            _ => None,
        };
        Ok(Self {
            unit,
            line: line(payload.int()?),
            subprogram: payload.next()?,
        })
    }
}

fn line(number: Option<i64>) -> Option<u32> {
    number.and_then(|number| u32::try_from(number).ok())
}

// The breakpoint's number, or none when the server did not take it.
pub(super) fn read_breakpoint(mut payload: Payload) -> Result<Option<i64>, DebugError> {
    let status = payload.int()?;
    let number = payload.int()?;
    Ok(number.filter(|_| status == Some(SUCCESS)))
}

// None for a name that is not in scope there.
pub(super) fn read_values(mut payload: Payload, count: usize) -> Result<Vec<Option<DebugValue>>, DebugError> {
    (0..count)
        .map(|_| {
            let (status, text) = (payload.int()?.unwrap_or(UNREAD_STATUS), payload.next()?);
            Ok(match status {
                SUCCESS => Some(DebugValue::Text(text)),
                NULL_VALUE | NULL_COLLECTION => Some(DebugValue::Text(None)),
                INDEXED_TABLE => Some(DebugValue::Collection(None)),
                TOO_LONG => Some(DebugValue::Unreadable),
                _ => None,
            })
        })
        .collect()
}

// The lines with code and the number of the unit's last line. None when the server knows no such unit.
pub(super) fn read_line_map(mut payload: Payload) -> Result<Option<(Vec<u32>, u32)>, DebugError> {
    if payload.int()? != Some(SUCCESS) {
        return Ok(None);
    }
    let last = line(payload.int()?).unwrap_or_default();
    let mut map = String::new();
    while !payload.is_at_end() {
        map.push_str(&payload.next()?.unwrap_or_default());
    }
    Ok(Some((mapped_lines(&map, last), last)))
}

// A line has code when its bit is set: line N is bit N mod 8 of byte N / 8.
fn mapped_lines(map: &str, last: u32) -> Vec<u32> {
    let bytes = map.as_bytes().as_chunks::<2>().0.iter().map(|pair| {
        std::str::from_utf8(pair)
            .ok()
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
    });
    (0_u32..)
        .step_by(8)
        .zip(bytes)
        .flat_map(|(first, byte)| {
            let byte = byte.unwrap_or_default();
            (0..8)
                .filter(move |bit| byte & (1 << bit) != 0)
                .map(move |bit| first + bit)
        })
        .filter(|line| (1..=last).contains(line))
        .collect()
}

#[cfg(test)]
#[path = "dbms_statements_tests.rs"]
mod tests;
