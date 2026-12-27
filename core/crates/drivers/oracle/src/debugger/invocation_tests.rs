use tablepro_core::debug::DebugUnitKind;

use super::*;
use crate::debugger::unit::{Entry, Unit};

const DEFAULTED: bool = true;
const REQUIRED: bool = false;

fn parameter(name: &str, data_type: &str, mode: DebugParameterMode, has_default: bool) -> Parameter {
    Parameter {
        name: name.to_owned(),
        data_type: data_type.to_owned(),
        mode,
        has_default,
        type_owner: None,
        type_name: None,
        type_subname: None,
        pls_type: None,
    }
}

fn input(name: &str, data_type: &str, has_default: bool) -> Parameter {
    parameter(name, data_type, DebugParameterMode::Input, has_default)
}

fn output(name: &str, data_type: &str) -> Parameter {
    parameter(name, data_type, DebugParameterMode::Output, REQUIRED)
}

fn standalone(name: &str, kind: DebugUnitKind, parameters: Vec<Parameter>, result: Option<&str>) -> EntryPoint {
    EntryPoint {
        entry: Entry {
            unit: Unit::new("PROBE", name, kind),
            subprogram: name.to_owned(),
            subprogram_id: 1,
        },
        parameters,
        result: result.map(|data_type| output("", data_type)),
    }
}

fn procedure(parameters: Vec<Parameter>) -> EntryPoint {
    standalone("P", DebugUnitKind::Procedure, parameters, None)
}

fn overload(subprogram: &str, subprogram_id: i64, parameters: Vec<Parameter>, result: Option<&str>) -> EntryPoint {
    EntryPoint {
        entry: Entry {
            unit: Unit::new("PROBE", "PKG_OVER", DebugUnitKind::PackageBody),
            subprogram: subprogram.to_owned(),
            subprogram_id,
        },
        parameters,
        result: result.map(|data_type| output("", data_type)),
    }
}

fn given(arguments: &[(&str, DebugArgumentValue)]) -> Arguments {
    arguments
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> DebugArgumentValue {
    DebugArgumentValue::Text(value.to_owned())
}

fn holds(invocation: &Invocation, parts: &[&str]) {
    for part in parts {
        assert!(
            invocation.block.contains(part),
            "{part} is not in\n{}",
            invocation.block
        );
    }
}

#[test]
fn arguments_are_named_and_defaults_are_left_out() {
    let entry = standalone(
        "F_CALC",
        DebugUnitKind::Function,
        vec![
            input("P_A", "NUMBER", REQUIRED),
            input("P_B", "VARCHAR2", DEFAULTED),
            input("P_FLAG", "PL/SQL BOOLEAN", DEFAULTED),
        ],
        Some("NUMBER"),
    );
    let arguments = given(&[
        ("P_A", text("21")),
        ("P_B", DebugArgumentValue::Default),
        ("P_FLAG", text("false")),
    ]);

    let invocation = Invocation::of(&entry, &arguments, 23).unwrap();

    assert_eq!(invocation.binds, ["21", "FALSE"]);
    holds(
        &invocation,
        &[
            "  l_arg1 NUMBER;",
            "  l_arg3 BOOLEAN;",
            "  l_arg1 := TO_NUMBER(:1);",
            "  l_arg3 := CASE :2 WHEN 'TRUE' THEN TRUE WHEN 'FALSE' THEN FALSE END;",
            "l_result := \"PROBE\".\"F_CALC\"(\"P_A\" => l_arg1, \"P_FLAG\" => l_arg3);",
            "put('F_CALC');",
            "OPEN :rows FOR",
        ],
    );
    assert!(!invocation.block.contains("\"P_B\""));
}

#[test]
fn output_parameters_are_declared_passed_and_reported() {
    let mut row = parameter("P_ROW", "PL/SQL RECORD", DebugParameterMode::InputOutput, REQUIRED);
    row.type_owner = Some("PROBE".to_owned());
    row.type_name = Some("PKG".to_owned());
    row.type_subname = Some("REC_T".to_owned());
    let entry = standalone(
        "P_WRITE",
        DebugUnitKind::Procedure,
        vec![input("P_NOTE", "VARCHAR2", REQUIRED), output("P_COUNT", "NUMBER"), row],
        None,
    );
    let arguments = given(&[
        ("P_NOTE", DebugArgumentValue::Null),
        ("P_ROW", DebugArgumentValue::Null),
    ]);

    let invocation = Invocation::of(&entry, &arguments, 23).unwrap();

    assert!(invocation.binds.is_empty());
    holds(
        &invocation,
        &[
            "l_arg1 VARCHAR2(32767);",
            "l_arg2 NUMBER;",
            "l_arg3 \"PROBE\".\"PKG\".\"REC_T\";",
            "\"PROBE\".\"P_WRITE\"(\"P_NOTE\" => l_arg1, \"P_COUNT\" => l_arg2, \"P_ROW\" => l_arg3);",
            "put('1');",
            "put(TO_CHAR(l_arg2));",
        ],
    );
    assert!(!invocation.block.contains("=> NULL"));
}

#[test]
fn each_overload_is_called_with_its_own_types() {
    let show = |id, data_type| overload("SHOW", id, vec![input("P_X", data_type, REQUIRED)], None);
    let five = given(&[("P_X", text("5"))]);

    let number = Invocation::of(&show(1, "NUMBER"), &five, 23).unwrap();
    holds(
        &number,
        &[
            "  l_arg1 NUMBER;",
            "  l_arg1 := TO_NUMBER(:1);",
            "\"PROBE\".\"PKG_OVER\".\"SHOW\"(\"P_X\" => l_arg1);",
        ],
    );
    let word = Invocation::of(&show(2, "VARCHAR2"), &five, 23).unwrap();
    holds(&word, &["  l_arg1 VARCHAR2(32767);", "  l_arg1 := :1;"]);
    let null = Invocation::of(&show(2, "VARCHAR2"), &given(&[("P_X", DebugArgumentValue::Null)]), 23).unwrap();
    holds(&null, &["  l_arg1 VARCHAR2(32767);", "(\"P_X\" => l_arg1);"]);
    assert!(!null.block.contains("l_arg1 :="));
}

#[test]
fn text_becomes_a_date_an_interval_or_an_integer_by_name() {
    let mut count = input("P_N", "BINARY_INTEGER", REQUIRED);
    count.pls_type = Some("PLS_INTEGER".to_owned());
    let entry = procedure(vec![
        input("P_D", "DATE", REQUIRED),
        input("P_T", "TIMESTAMP WITH TIME ZONE", REQUIRED),
        input("P_I", "INTERVAL DAY TO SECOND", REQUIRED),
        count,
    ]);
    let arguments = given(&[
        ("P_D", text("2024-01-02")),
        ("P_T", text("x")),
        ("P_I", text("+00 01:00:00")),
        ("P_N", text("3")),
    ]);

    holds(
        &Invocation::of(&entry, &arguments, 23).unwrap(),
        &[
            "l_arg1 := TO_DATE(:1);",
            "l_arg2 := TO_TIMESTAMP_TZ(:2);",
            "l_arg3 := TO_DSINTERVAL(:3);",
            "l_arg4 PLS_INTEGER;",
        ],
    );
}

#[test]
fn text_is_refused_for_a_collection_and_a_file() {
    let mut list = input("P_LIST", "TABLE", REQUIRED);
    list.type_owner = Some("PROBE".to_owned());
    list.type_name = Some("NUM_LIST".to_owned());
    let file = procedure(vec![input("F", "BFILE", REQUIRED)]);

    assert_eq!(
        Invocation::of(&procedure(vec![list]), &given(&[("P_LIST", text("1,2"))]), 23),
        Err(DebugError::ArgumentTakesNoText {
            name: "P_LIST".to_owned(),
            type_name: "PROBE.NUM_LIST".to_owned()
        })
    );
    assert_eq!(
        Invocation::of(&file, &given(&[("F", text("x"))]), 23),
        Err(DebugError::ArgumentTakesNoText {
            name: "F".to_owned(),
            type_name: "BFILE".to_owned()
        })
    );
    holds(
        &Invocation::of(&file, &given(&[("F", DebugArgumentValue::Null)]), 23).unwrap(),
        &["  l_arg1 BFILE;", "(\"F\" => l_arg1);"],
    );
}

#[test]
fn an_argument_the_routine_does_not_take_is_refused() {
    let entry = procedure(vec![input("Y", "NUMBER", REQUIRED)]);

    assert_eq!(
        Invocation::of(&entry, &given(&[("X", text("42"))]), 23),
        Err(DebugError::PlanOutdated { name: "P".to_owned() })
    );
}

#[test]
fn an_identity_changes_with_the_signature_and_still_names_the_entry() {
    let asked = procedure(vec![input("X", "NUMBER", REQUIRED)]);
    let identity = asked.identity();

    assert_eq!(EntryPoint::named_by(&identity), Some(asked.entry.clone()));
    assert_eq!(procedure(vec![input("X", "NUMBER", REQUIRED)]).identity(), identity);
    for changed in [
        vec![input("Y", "NUMBER", REQUIRED)],
        vec![input("X", "VARCHAR2", REQUIRED)],
        vec![input("X", "NUMBER", DEFAULTED)],
        vec![output("X", "NUMBER")],
        vec![input("X", "NUMBER", REQUIRED), input("Z", "NUMBER", REQUIRED)],
        vec![],
    ] {
        assert_ne!(procedure(changed.clone()).identity(), identity, "{changed:?}");
    }
    let slashed = procedure(vec![input("a/b", "NUMBER", REQUIRED)]);
    assert_eq!(EntryPoint::named_by(&slashed.identity()), Some(slashed.entry));
}

#[test]
fn a_boolean_takes_only_what_reads_as_one() {
    let entry = procedure(vec![input("P_FLAG", "PL/SQL BOOLEAN", REQUIRED)]);
    let bound = |value: &str| Invocation::of(&entry, &given(&[("P_FLAG", text(value))]), 23).map(|call| call.binds);

    for (value, expected) in [
        ("true", "TRUE"),
        (" False\n", "FALSE"),
        ("1", "TRUE"),
        ("0", "FALSE"),
        ("", ""),
    ] {
        assert_eq!(bound(value), Ok(vec![expected.to_owned()]), "{value:?}");
    }
    for value in ["ture", "yes", " ", "10"] {
        assert_eq!(
            bound(value),
            Err(DebugError::ArgumentInvalid {
                name: "P_FLAG".to_owned(),
                type_name: "PL/SQL BOOLEAN".to_owned(),
                text: value.to_owned()
            })
        );
    }
}

#[test]
fn a_type_without_a_name_cannot_be_passed_at_all() {
    let entry = procedure(vec![input("T", "PL/SQL TABLE", REQUIRED)]);

    assert_eq!(
        Invocation::of(&entry, &given(&[("T", DebugArgumentValue::Null)]), 23),
        Err(DebugError::ArgumentUndeclarable {
            name: "T".to_owned(),
            type_name: "PL/SQL TABLE".to_owned()
        })
    );
}

#[test]
fn a_value_is_written_whole_whatever_its_type() {
    for (data_type, put) in [
        ("CLOB", "put_lob(l_arg1);"),
        ("NCLOB", "put_national_lob(l_arg1);"),
        ("NVARCHAR2", "put_national(l_arg1);"),
        ("RAW", "put_raw(l_arg1);"),
        ("VARCHAR2", "put(TO_CHAR(l_arg1));"),
    ] {
        let entry = procedure(vec![output("P", data_type)]);
        holds(&Invocation::of(&entry, &given(&[]), 23).unwrap(), &[put]);
    }
}

// A CALL of 11.2 brings no line over 4,000 bytes, and a block may read one only where `sys` is the schema.
#[test]
fn an_old_server_is_asked_for_a_printed_line_by_a_block_of_its_own() {
    let entry = procedure(Vec::new());
    let of = |major| Invocation::of(&entry, &given(&[]), major).unwrap();
    let call = "l_get_line := 'CALL sys.DBMS_OUTPUT.GET_LINE(:1, :2)';";
    let read = "EXECUTE IMMEDIATE l_get_line USING OUT l_line, OUT l_status;";
    let block = "l_get_line := 'BEGIN sys.DBMS_OUTPUT.GET_LINE(:1, :2); END;';";
    holds(&of(11), &[call, "NAME_RESOLVE(''sys.DBMS_OUTPUT''", block, read]);
    holds(&of(12), &[call, read]);
    assert!(!of(12).block.contains("NAME_RESOLVE"));
}

// A package named SYS in the routine's schema would answer such a call itself, as the person.
#[test]
fn the_block_calls_no_supplied_package_by_itself() {
    for major in [11, 12, 23] {
        let block = Invocation::of(&procedure(vec![output("P", "RAW")]), &given(&[]), major)
            .unwrap()
            .block;
        for (at, _) in block.to_lowercase().match_indices("sys.") {
            let before = &block[..at];
            let is_text = before.lines().last().unwrap_or_default().matches('\'').count() % 2 == 1;
            assert!(is_text || block[at..].starts_with("SYS.DUAL"), "{}", &block[at..]);
        }
    }
}

#[test]
fn a_report_holds_the_outputs_and_the_printed_lines() {
    let read = |fields: &[Option<&str>]| Report::read(Payload::from_pieces(&payload::encode(fields)).unwrap()).unwrap();

    assert_eq!(
        read(&[
            Some("S"),
            None,
            Some("2"),
            Some("F_CALC"),
            Some("42"),
            Some("P_COUNT"),
            None,
            Some("probe total=3.3"),
            None,
        ]),
        Report {
            error: None,
            outputs: vec![
                ("F_CALC".to_owned(), Some("42".to_owned())),
                ("P_COUNT".to_owned(), None)
            ],
            lines: vec!["probe total=3.3".to_owned(), String::new()],
        }
    );
    assert_eq!(
        read(&[Some("F"), Some("ORA-01476: divisor is equal to zero"), Some("0")]).error,
        Some("ORA-01476: divisor is equal to zero".to_owned())
    );
}

fn defaults_needed(parameters: &[&str]) -> Result<(), DebugError> {
    Err(DebugError::AmbiguousDefaults {
        subprogram: "P".to_owned(),
        parameters: parameters.iter().map(|name| (*name).to_owned()).collect(),
    })
}

#[test]
fn a_default_that_tells_two_overloads_apart_needs_a_value() {
    let number = overload("P", 1, vec![input("X", "NUMBER", DEFAULTED)], None);
    let word = overload("P", 2, vec![input("X", "VARCHAR2", DEFAULTED)], None);
    let both = [number.clone(), word.clone()];

    assert_eq!(refuse_ambiguous(&number, &given(&[]), &both), defaults_needed(&["X"]));
    assert_eq!(
        refuse_ambiguous(&word, &given(&[("X", DebugArgumentValue::Default)]), &both),
        defaults_needed(&["X"])
    );
    assert_eq!(refuse_ambiguous(&number, &given(&[("X", text("5"))]), &both), Ok(()));
    assert_eq!(
        refuse_ambiguous(&number, &given(&[("X", DebugArgumentValue::Null)]), &both),
        Ok(())
    );
}

#[test]
fn a_call_another_overload_always_matches_cannot_be_made() {
    let short = overload("P", 1, vec![input("A", "NUMBER", REQUIRED)], None);
    let long = overload(
        "P",
        2,
        vec![input("A", "NUMBER", REQUIRED), input("B", "VARCHAR2", DEFAULTED)],
        None,
    );
    let both = [short.clone(), long.clone()];
    let one = given(&[("A", text("1"))]);

    assert_eq!(refuse_ambiguous(&long, &one, &both), defaults_needed(&["B"]));
    assert_eq!(
        refuse_ambiguous(&long, &given(&[("A", text("1")), ("B", text("y"))]), &both),
        Ok(())
    );
    assert_eq!(
        refuse_ambiguous(&short, &one, &both),
        Err(DebugError::AmbiguousCall {
            subprogram: "P".to_owned()
        })
    );
}

#[test]
fn overloads_the_call_cannot_match_are_no_rivals() {
    let number = overload("P", 1, vec![input("X", "NUMBER", DEFAULTED)], None);
    let others = [
        number.clone(),
        overload(
            "P",
            2,
            vec![input("X", "VARCHAR2", DEFAULTED), input("Z", "DATE", REQUIRED)],
            None,
        ),
        overload("P", 3, vec![input("X", "VARCHAR2", DEFAULTED)], Some("NUMBER")),
        overload("Q", 4, vec![input("X", "VARCHAR2", DEFAULTED)], None),
    ];
    let numbers_out = overload(
        "P",
        1,
        vec![output("R", "NUMBER"), input("X", "NUMBER", DEFAULTED)],
        None,
    );
    let words_out = overload(
        "P",
        2,
        vec![output("R", "VARCHAR2"), input("X", "VARCHAR2", DEFAULTED)],
        None,
    );

    assert_eq!(refuse_ambiguous(&number, &given(&[]), &others), Ok(()));
    assert_eq!(refuse_ambiguous(&number, &given(&[]), &[]), Ok(()));
    assert_eq!(
        refuse_ambiguous(&numbers_out, &given(&[]), &[numbers_out.clone(), words_out]),
        Ok(())
    );
}
