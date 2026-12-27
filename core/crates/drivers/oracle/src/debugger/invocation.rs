use std::collections::HashMap;

use tablepro_core::debug::{DebugArgumentValue, DebugError, DebugParameterMode};

use super::entry_point::{EntryPoint, Parameter};
use super::payload::{self, Payload};
use super::unit::{literal, quoted};
use crate::server_output;

const MAX_OUTPUT_LINES: u32 = 10_000;

pub(super) type Arguments = HashMap<String, DebugArgumentValue>;

// The block that calls the routine. Its payload is `S` or `F`, the error, how many outputs, the name and the value of
// each, then every line of DBMS_OUTPUT. A failure is caught so that what the routine printed survives it, and the
// caller rolls back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Invocation {
    pub(super) block: String,
    pub(super) binds: Vec<String>,
}

fn value_of(parameter: &Parameter, arguments: &Arguments) -> DebugArgumentValue {
    match (arguments.get(&parameter.name), parameter.has_default) {
        (Some(value), _) => value.clone(),
        (None, true) => DebugArgumentValue::Default,
        (None, false) => DebugArgumentValue::Null,
    }
}

fn is_left_out(parameter: &Parameter, arguments: &Arguments) -> bool {
    parameter.mode == DebugParameterMode::Input
        && parameter.has_default
        && value_of(parameter, arguments) == DebugArgumentValue::Default
}

#[derive(Default)]
struct Call {
    declarations: Vec<String>,
    assignments: Vec<String>,
    passed: Vec<String>,
    outputs: Vec<(String, String)>,
    binds: Vec<String>,
}

impl Call {
    // Each argument is a local of the parameter's own type, NULL included: Oracle picks an overload by the types it is
    // given, and a bare NULL or a text bind matches more than one.
    fn pass(&mut self, number: usize, parameter: &Parameter, value: &DebugArgumentValue) -> Result<(), DebugError> {
        let undeclarable = || DebugError::ArgumentUndeclarable {
            name: parameter.name.clone(),
            type_name: parameter.shown_type(),
        };
        let local = format!("l_arg{number}");
        let declaration = parameter.declaration().ok_or_else(undeclarable)?;
        self.declarations.push(format!("  {local} {declaration};"));
        if let (true, DebugArgumentValue::Text(text)) = (parameter.mode != DebugParameterMode::Output, value) {
            let bind = format!(":{}", self.binds.len() + 1);
            let converted = parameter
                .value_of(&bind)
                .ok_or_else(|| DebugError::ArgumentTakesNoText {
                    name: parameter.name.clone(),
                    type_name: parameter.shown_type(),
                })?;
            let bound = parameter.bound(text).ok_or_else(|| DebugError::ArgumentInvalid {
                name: parameter.name.clone(),
                type_name: parameter.shown_type(),
                text: text.clone(),
            })?;
            self.binds.push(bound);
            self.assignments.push(format!("  {local} := {converted};"));
        }
        self.passed.push(format!("{} => {local}", quoted(&parameter.name)));
        if parameter.mode != DebugParameterMode::Input
            && let Some(put) = parameter.put(&local)
        {
            self.outputs.push((parameter.name.clone(), put));
        }
        Ok(())
    }
}

impl Invocation {
    // `major` is the server's version.
    pub(super) fn of(entry_point: &EntryPoint, arguments: &Arguments, major: u32) -> Result<Self, DebugError> {
        let entry = &entry_point.entry;
        let takes = |name: &String| entry_point.parameters.iter().any(|parameter| parameter.name == *name);
        if !arguments.keys().all(takes) {
            return Err(DebugError::PlanOutdated {
                name: entry.subprogram.clone(),
            });
        }
        let mut call = Call::default();
        for (index, parameter) in entry_point.parameters.iter().enumerate() {
            if !is_left_out(parameter, arguments) {
                call.pass(index + 1, parameter, &value_of(parameter, arguments))?;
            }
        }
        let mut path = vec![quoted(&entry.unit.owner)];
        if entry.is_packaged() {
            path.push(quoted(&entry.unit.name));
        }
        path.push(quoted(&entry.subprogram));
        let mut statement = match call.passed.is_empty() {
            true => format!("{};", path.join(".")),
            false => format!("{}({});", path.join("."), call.passed.join(", ")),
        };
        if let Some(result) = &entry_point.result {
            let declaration = result.declaration().ok_or_else(|| DebugError::ArgumentUndeclarable {
                name: entry.subprogram.clone(),
                type_name: result.shown_type(),
            })?;
            call.declarations.push(format!("  l_result {declaration};"));
            statement = format!("l_result := {statement}");
            if let Some(put) = result.put("l_result") {
                call.outputs.insert(0, (entry.subprogram.clone(), put));
            }
        }
        Ok(Self {
            block: block(&call, &statement, major),
            binds: call.binds,
        })
    }
}

fn block(call: &Call, statement: &str, major: u32) -> String {
    let outputs: Vec<String> = call
        .outputs
        .iter()
        .map(|(name, put)| format!("    put({});\n    {put};", literal(name)))
        .collect();
    format!(
        "DECLARE
  l_failed BOOLEAN := FALSE;
  l_error VARCHAR2(32767);
  l_line VARCHAR2(32767);
  l_status INTEGER;
  l_get_line VARCHAR2(200);
  l_lines PLS_INTEGER := 0;
{declarations}
{helpers}
BEGIN
{assignments}
  BEGIN
    {statement}
  EXCEPTION
    WHEN OTHERS THEN
      l_failed := TRUE;
      l_error := SQLERRM;
  END;
  IF l_failed THEN
    put('F');
    put(l_error);
    put('0');
  ELSE
    put('S');
    put(NULL);
    put('{count}');
{outputs}
  END IF;
  {choose_get_line}
  LOOP
    EXIT WHEN l_lines >= {MAX_OUTPUT_LINES};
    {get_line};
    EXIT WHEN l_status <> 0;
    put(l_line);
    l_lines := l_lines + 1;
  END LOOP;
{open_cursor}
END;",
        declarations = call.declarations.join("\n"),
        helpers = payload::long_declarations(),
        choose_get_line = server_output::choose_get_line(major, "l_get_line"),
        get_line = server_output::get_line("l_get_line", "l_line", "l_status"),
        assignments = call.assignments.join("\n"),
        count = call.outputs.len(),
        outputs = outputs.join("\n"),
        open_cursor = payload::open_cursor(),
    )
}

// Oracle picks an overload by the named arguments it is given, so leaving some at their defaults can make two fit
// (PLS-00307). ALL_ARGUMENTS does not tell a default, so only the person can give the value that settles it.
pub(super) fn refuse_ambiguous(
    entry_point: &EntryPoint,
    arguments: &Arguments,
    overloads: &[EntryPoint],
) -> Result<(), DebugError> {
    let (left_out, passed): (Vec<&Parameter>, Vec<&Parameter>) = entry_point
        .parameters
        .iter()
        .partition(|parameter| is_left_out(parameter, arguments));
    let takes = |other: &EntryPoint, parameter: &Parameter| {
        other
            .parameters
            .iter()
            .any(|taken| taken.name == parameter.name && taken.declaration() == parameter.declaration())
    };
    let subprogram = &entry_point.entry.subprogram;
    let rival = overloads.iter().find(|other| {
        other.entry.unit == entry_point.entry.unit
            && other.entry.subprogram == *subprogram
            && other.entry.subprogram_id != entry_point.entry.subprogram_id
            && other.result.is_none() == entry_point.result.is_none()
            && passed.iter().all(|parameter| takes(other, parameter))
            && other.parameters.iter().all(|parameter| {
                passed.iter().any(|given| given.name == parameter.name)
                    || (parameter.mode == DebugParameterMode::Input && parameter.has_default)
            })
    });
    let Some(rival) = rival else {
        return Ok(());
    };
    let parameters: Vec<String> = left_out
        .into_iter()
        .filter(|parameter| !takes(rival, parameter))
        .map(|parameter| parameter.name.clone())
        .collect();
    let subprogram = subprogram.clone();
    Err(match parameters.is_empty() {
        true => DebugError::AmbiguousCall { subprogram },
        false => DebugError::AmbiguousDefaults { subprogram, parameters },
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Report {
    // The error the routine raised, when it did.
    pub(super) error: Option<String>,
    pub(super) outputs: Vec<(String, Option<String>)>,
    pub(super) lines: Vec<String>,
}

impl Report {
    pub(super) fn read(mut payload: Payload) -> Result<Self, DebugError> {
        let succeeded = payload.next()?.as_deref() == Some("S");
        let error = payload.next()?;
        let mut outputs = Vec::new();
        for _ in 0..payload.int()?.unwrap_or_default() {
            outputs.push((payload.next()?.unwrap_or_default(), payload.next()?));
        }
        let mut lines = Vec::new();
        while !payload.is_at_end() {
            lines.push(payload.next()?.unwrap_or_default());
        }
        Ok(Self {
            error: (!succeeded).then(|| error.unwrap_or_default()),
            outputs,
            lines,
        })
    }
}

#[cfg(test)]
#[path = "invocation_tests.rs"]
mod tests;
