use std::collections::BTreeMap;

use tablepro_core::DriverError;
use tablepro_core::debug::{DebugParameterMode, DebugPrivilege, DebugTarget};

use super::entry_point::{EntryPoint, Parameter};
use super::unit::{Entry, Unit, has_subprograms, keyword, kind_of};
use crate::catalog::Cells;
use crate::encode::text;
use crate::session::Session;

const TARGETS_SQL: &str = "SELECT object_name, object_type FROM sys.all_objects \
    WHERE owner = :1 AND object_type IN ('PROCEDURE', 'FUNCTION', 'PACKAGE BODY') \
    ORDER BY object_type, object_name";

pub(super) fn targets(session: &Session<'_>, owner: &str) -> Result<Vec<DebugTarget>, DriverError> {
    let rows = session.rows(TARGETS_SQL, &[text(owner)])?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let cells = Cells::new(row, "ALL_OBJECTS");
            let kind = kind_of(&cells.text(1)?)?;
            Some(Unit::new(owner, cells.text(0)?, kind).target())
        })
        .collect())
}

const SETTINGS_SQL: &str = "SELECT plsql_optimize_level, plsql_debug FROM sys.all_plsql_object_settings \
    WHERE owner = :1 AND name = :2 AND type = :3";

// At optimize level 2 without PLSQL_DEBUG the server still accepts a breakpoint, and never stops at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Readiness {
    Ready,
    NeedsDebugCompile,
    NotVisible,
}

impl Readiness {
    fn of(settings: Option<(Option<i64>, bool)>) -> Self {
        match settings {
            None => Self::NotVisible,
            Some((_, true) | (Some(..=1), _)) => Self::Ready,
            Some(_) => Self::NeedsDebugCompile,
        }
    }
}

pub(super) fn readiness(session: &Session<'_>, unit: &Unit) -> Result<Readiness, DriverError> {
    let code = unit.code_unit();
    let binds = [text(&code.owner), text(&code.name), text(keyword(code.kind))];
    let rows = session.rows(SETTINGS_SQL, &binds)?;
    Ok(Readiness::of(rows.first().map(|row| {
        let cells = Cells::new(row, "ALL_PLSQL_OBJECT_SETTINGS");
        (cells.int(0), cells.is(1, "TRUE"))
    })))
}

const PRIVILEGES_SQL: &str = "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER'), \
    (SELECT COUNT(*) FROM sys.session_privs WHERE privilege = 'DEBUG CONNECT SESSION'), \
    (SELECT COUNT(*) FROM sys.session_privs WHERE privilege = 'DEBUG ANY PROCEDURE'), \
    (SELECT COUNT(*) FROM sys.all_tab_privs WHERE table_schema = :1 AND table_name = :2 AND privilege = 'DEBUG') \
    FROM sys.dual";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Privileges {
    user: String,
    connect_session: bool,
    any_procedure: bool,
    on_unit: bool,
}

impl Privileges {
    fn missing(self, unit: &Unit) -> Option<DebugPrivilege> {
        if !self.connect_session {
            return Some(DebugPrivilege::ConnectSession { user: Some(self.user) });
        }
        let allowed = unit.owner == self.user || self.any_procedure || self.on_unit;
        (!allowed).then(|| DebugPrivilege::OnUnit {
            schema: unit.owner.clone(),
            name: unit.name.clone(),
            user: self.user,
        })
    }
}

pub(super) fn missing_privilege(session: &Session<'_>, unit: &Unit) -> Result<Option<DebugPrivilege>, DriverError> {
    let rows = session.rows(PRIVILEGES_SQL, &[text(&unit.owner), text(&unit.name)])?;
    let cells = Cells::new(rows.first().map(Vec::as_slice).unwrap_or_default(), "SESSION_PRIVS");
    let has = |index| cells.int(index).unwrap_or_default() > 0;
    let privileges = Privileges {
        user: cells.required_text(0)?,
        connect_session: has(1),
        any_procedure: has(2),
        on_unit: has(3),
    };
    Ok(privileges.missing(unit))
}

// One row for each argument. A subprogram without any comes back once with NULLs.
fn entry_points_sql(unit: &Unit) -> String {
    let subprograms = match has_subprograms(unit.kind) {
        true => "p.object_type = 'PACKAGE' AND p.procedure_name IS NOT NULL",
        false => "p.object_type IN ('PROCEDURE', 'FUNCTION') AND p.procedure_name IS NULL",
    };
    format!(
        "SELECT NVL(p.procedure_name, p.object_name), p.subprogram_id, a.position, a.argument_name, a.data_type, \
            a.in_out, a.defaulted, a.type_owner, a.type_name, a.type_subname, a.pls_type \
         FROM sys.all_procedures p \
         LEFT JOIN sys.all_arguments a \
            ON a.object_id = p.object_id AND a.subprogram_id = p.subprogram_id AND a.data_level = 0 \
         WHERE p.owner = :1 AND p.object_name = :2 AND {subprograms} \
         ORDER BY p.subprogram_id, a.sequence"
    )
}

struct ArgumentRow {
    subprogram: String,
    subprogram_id: i64,
    position: i64,
    argument: Option<Parameter>,
}

pub(super) fn entry_points(session: &Session<'_>, unit: &Unit) -> Result<Vec<EntryPoint>, DriverError> {
    let rows = session.rows(&entry_points_sql(unit), &[text(&unit.owner), text(&unit.name)])?;
    let arguments = rows.iter().filter_map(|row| {
        let cells = Cells::new(row, "ALL_ARGUMENTS");
        let argument = cells.text(4).map(|data_type| Parameter {
            name: cells.text(3).unwrap_or_default(),
            data_type,
            mode: match cells.text(5).as_deref() {
                Some("OUT") => DebugParameterMode::Output,
                Some("IN/OUT" | "IN OUT") => DebugParameterMode::InputOutput,
                _ => DebugParameterMode::Input,
            },
            has_default: cells.yes(6),
            type_owner: cells.text(7),
            type_name: cells.text(8),
            type_subname: cells.text(9),
            pls_type: cells.text(10),
        });
        Some(ArgumentRow {
            subprogram: cells.text(0)?,
            subprogram_id: cells.int(1)?,
            position: cells.int(2).unwrap_or_default(),
            argument,
        })
    });
    Ok(grouped(unit, arguments))
}

fn grouped(unit: &Unit, rows: impl Iterator<Item = ArgumentRow>) -> Vec<EntryPoint> {
    let mut entries: BTreeMap<i64, EntryPoint> = BTreeMap::new();
    for row in rows {
        let entry = entries.entry(row.subprogram_id).or_insert_with(|| EntryPoint {
            entry: Entry {
                unit: unit.code_unit(),
                subprogram: row.subprogram,
                subprogram_id: row.subprogram_id,
            },
            parameters: Vec::new(),
            result: None,
        });
        match row.argument {
            Some(result) if row.position == 0 && result.name.is_empty() => entry.result = Some(result),
            Some(parameter) => entry.parameters.push(parameter),
            None => {}
        }
    }
    entries.into_values().collect()
}

// A service in use has an adapter. Everyone may read the view, which shows a session to itself.
const ENCRYPTION_SQL: &str = "SELECT COUNT(*) FROM sys.v_$session_connect_info \
    WHERE sid = SYS_CONTEXT('USERENV', 'SID') \
    AND LOWER(network_service_banner) LIKE '% encryption service adapter%'";

pub(super) fn is_encrypted(session: &Session<'_>) -> Result<bool, DriverError> {
    let rows = session.rows(ENCRYPTION_SQL, &[])?;
    let adapters = rows.first().map(|row| Cells::new(row, "V$SESSION_CONNECT_INFO").int(0));
    Ok(adapters.flatten() != Some(0))
}

pub(super) const SOURCE_SQL: &str = "SELECT TO_CHAR(line), text FROM sys.all_source \
    WHERE owner = :1 AND name = :2 AND type = :3 ORDER BY line";

// More than any unit compiles with. A larger number is a server that wants the memory for the lines before it.
const MOST_LINES: usize = 1_000_000;

// Each line stays where ALL_SOURCE numbers it, because both debuggers report those numbers. None without source, or with
// numbers no unit has.
pub(super) fn assembled_source(rows: &[Vec<Option<String>>]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for row in rows {
        let Some(line) = cell(row, 0).and_then(|line| line.trim().parse::<usize>().ok()) else {
            continue;
        };
        let Some(index) = line.checked_sub(1) else {
            continue;
        };
        if index >= MOST_LINES {
            return None;
        }
        if lines.len() <= index {
            lines.resize(index + 1, String::new());
        }
        let text = cell(row, 1).unwrap_or_default();
        let text = text.strip_suffix('\n').unwrap_or(text);
        if let Some(kept) = lines.get_mut(index) {
            kept.push_str(text.strip_suffix('\r').unwrap_or(text));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(super) fn cell(row: &[Option<String>], index: usize) -> Option<&str> {
    row.get(index).and_then(Option::as_deref)
}

#[cfg(test)]
mod tests {
    use tablepro_core::debug::DebugUnitKind;

    use super::*;

    fn body() -> Unit {
        Unit::new("PROBE", "PKG_CALC", DebugUnitKind::PackageBody)
    }

    fn argument(name: &str, data_type: &str, mode: DebugParameterMode) -> Parameter {
        Parameter {
            name: name.to_owned(),
            data_type: data_type.to_owned(),
            mode,
            has_default: false,
            type_owner: None,
            type_name: None,
            type_subname: None,
            pls_type: None,
        }
    }

    #[test]
    fn a_unit_is_ready_with_debug_information_however_it_was_compiled() {
        assert_eq!(Readiness::of(Some((Some(2), true))), Readiness::Ready);
        assert_eq!(Readiness::of(Some((Some(1), false))), Readiness::Ready);
        assert_eq!(Readiness::of(Some((Some(0), false))), Readiness::Ready);
        assert_eq!(Readiness::of(Some((Some(2), false))), Readiness::NeedsDebugCompile);
        assert_eq!(Readiness::of(None), Readiness::NotVisible);
    }

    #[test]
    fn a_missing_privilege_names_what_to_grant() {
        let held = |user: &str, connect_session, any_procedure, on_unit| {
            let privileges = Privileges {
                user: user.to_owned(),
                connect_session,
                any_procedure,
                on_unit,
            };
            privileges.missing(&body())
        };
        let on_unit = DebugPrivilege::OnUnit {
            schema: "PROBE".to_owned(),
            name: "PKG_CALC".to_owned(),
            user: "NOACL".to_owned(),
        };

        assert_eq!(
            held("PROBE", false, false, false),
            Some(DebugPrivilege::ConnectSession {
                user: Some("PROBE".to_owned())
            })
        );
        assert_eq!(held("PROBE", true, false, false), None);
        assert_eq!(held("NOACL", true, false, false), Some(on_unit));
        assert_eq!(held("NOACL", true, false, true), None);
        assert_eq!(held("NOACL", true, true, false), None);
    }

    #[test]
    fn overloads_are_kept_apart_and_a_result_is_no_parameter() {
        let row = |subprogram: &str, subprogram_id, position, argument| ArgumentRow {
            subprogram: subprogram.to_owned(),
            subprogram_id,
            position,
            argument,
        };
        let number = |name| Some(argument(name, "NUMBER", DebugParameterMode::Input));
        let result = || Some(argument("", "NUMBER", DebugParameterMode::Output));
        let mut count = argument("P_N", "BINARY_INTEGER", DebugParameterMode::Input);
        count.pls_type = Some("PLS_INTEGER".to_owned());
        let rows = [
            row("ADD_TAX", 1, 0, result()),
            row("ADD_TAX", 1, 1, number("P_AMOUNT")),
            row("ADD_TAX", 2, 0, result()),
            row("ADD_TAX", 2, 1, number("P_AMOUNT")),
            row("ADD_TAX", 2, 2, number("P_RATE")),
            row("RUN", 3, 1, Some(count)),
            row("RESET", 4, 0, None),
        ];

        let entries = grouped(&body(), rows.into_iter());

        let signatures: Vec<String> = entries.iter().map(EntryPoint::signature).collect();
        assert_eq!(
            signatures,
            [
                "ADD_TAX(P_AMOUNT NUMBER) RETURN NUMBER",
                "ADD_TAX(P_AMOUNT NUMBER, P_RATE NUMBER) RETURN NUMBER",
                "RUN(P_N PLS_INTEGER)",
                "RESET",
            ]
        );
        assert_eq!(entries[1].entry.identity(), "PACKAGE BODY/PROBE/PKG_CALC/ADD_TAX/2");
    }

    fn source(rows: &[(&str, &str)]) -> Option<String> {
        let rows: Vec<Vec<Option<String>>> = rows
            .iter()
            .map(|(line, text)| vec![Some((*line).to_owned()), Some((*text).to_owned())])
            .collect();
        assembled_source(&rows)
    }

    #[test]
    fn source_lines_stay_where_the_server_numbers_them() {
        assert_eq!(
            source(&[("1", "package body p as\n"), ("2", "  a number;\n"), ("4", "end p;")]).as_deref(),
            Some("package body p as\n  a number;\n\nend p;")
        );
        assert_eq!(source(&[]), None);
    }

    #[test]
    fn a_line_no_unit_reaches_takes_no_memory() {
        for line in ["10000000000", "1000001"] {
            assert_eq!(source(&[("1", "begin\n"), (line, "end;")]), None, "{line}");
        }
        assert!(source(&[("1000000", "end;")]).is_some());
    }

    #[test]
    fn a_line_loses_its_ending_and_nothing_else() {
        assert_eq!(
            source(&[
                ("1", "begin\r\n"),
                ("2", "\r\n"),
                ("3", "  x := 1; \r\n"),
                ("4", "end;")
            ])
            .as_deref(),
            Some("begin\n\n  x := 1; \nend;")
        );
    }
}
