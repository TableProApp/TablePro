use super::*;

// As ALL_SOURCE returned it.
const PACKAGE_BODY: &str = "package body pkg_calc as
  g_rate number := 0.1;
  function add_tax(p_amount number) return number is
    l_tax number;
  begin
    l_tax := p_amount * g_rate;
    return p_amount + l_tax;
  end add_tax;
  procedure run(p_n pls_integer) is
    l_total number := 0;
    l_name  varchar2(30) := 'probe';
  begin
    for i in 1 .. p_n loop
      l_total := l_total + add_tax(i);
    end loop;
    dbms_output.put_line(l_name || ' total=' || l_total);
  end run;
  function add_tax(p_amount number, p_rate number) return number is
  begin
    return p_amount + p_amount * p_rate;
  end add_tax;
end pkg_calc;";

fn names(scan: &DeclarationScan, line: u32) -> Vec<&str> {
    scan.candidates(line)
        .into_iter()
        .map(|declaration| declaration.name.as_str())
        .collect()
}

fn lookups(scan: &DeclarationScan, line: u32) -> Vec<String> {
    scan.candidates(line)
        .into_iter()
        .map(Declaration::lookup_name)
        .collect()
}

fn named<'a>(scan: &'a DeclarationScan, line: u32, name: &str) -> &'a Declaration {
    scan.candidates(line)
        .into_iter()
        .find(|declaration| declaration.name == name)
        .unwrap()
}

fn package_names(scan: &DeclarationScan) -> Vec<&str> {
    scan.package_variables()
        .map(|declaration| declaration.name.as_str())
        .collect()
}

#[test]
fn subprograms_know_their_lines() {
    let scan = DeclarationScan::new(PACKAGE_BODY);

    let lines: Vec<_> = scan
        .subprograms
        .iter()
        .map(|subprogram| (subprogram.name.as_str(), subprogram.header_line, subprogram.end_line))
        .collect();
    assert_eq!(
        lines,
        [("ADD_TAX", 3, Some(8)), ("RUN", 9, Some(17)), ("ADD_TAX", 18, Some(21))]
    );
    assert_eq!(scan.header_lines("ADD_TAX"), [3, 18]);
    assert_eq!(scan.header_lines("RUN"), [9]);
}

#[test]
fn candidates_follow_the_line_of_the_frame() {
    let scan = DeclarationScan::new(PACKAGE_BODY);

    assert_eq!(names(&scan, 6), ["P_AMOUNT", "L_TAX"]);
    assert_eq!(named(&scan, 6, "P_AMOUNT").kind, DeclarationKind::Parameter);
    assert_eq!(named(&scan, 6, "L_TAX").kind, DeclarationKind::Variable);
    assert_eq!(names(&scan, 14), ["P_N", "L_TOTAL", "L_NAME", "I"]);
    assert_eq!(names(&scan, 9), ["P_N", "L_TOTAL", "L_NAME"]);
    assert_eq!(names(&scan, 20), ["P_AMOUNT", "P_RATE"]);
    assert_eq!(named(&scan, 11, "L_NAME").type_text.as_deref(), Some("VARCHAR2(30)"));
    assert_eq!(package_names(&scan), ["G_RATE"]);
}

#[test]
fn a_loop_index_is_visible_only_inside_its_loop() {
    assert_eq!(
        names(&DeclarationScan::new(PACKAGE_BODY), 16),
        ["P_N", "L_TOTAL", "L_NAME"]
    );

    let shadowing = DeclarationScan::new(
        "procedure p is
  i varchar2(10) := 'outer';
begin
  for i in 1 .. 2 loop
    null;
  end loop;
  null;
end p;",
    );
    assert_eq!(named(&shadowing, 5, "I").kind, DeclarationKind::Iterator);
    assert_eq!(named(&shadowing, 7, "I").kind, DeclarationKind::Variable);
}

#[test]
fn a_local_may_have_the_name_of_a_method_modifier() {
    let scan = DeclarationScan::new(
        "procedure p is
  member number := 7;
  static constant varchar2(9) := 'x';
  final map;
  constructor exception;
begin
  null;
end p;",
    );

    assert_eq!(names(&scan, 7), ["MEMBER", "STATIC", "FINAL"]);
    assert_eq!(named(&scan, 7, "MEMBER").type_text.as_deref(), Some("NUMBER"));
}

#[test]
fn a_method_of_a_type_body_is_a_subprogram() {
    let scan = DeclarationScan::new(
        "type body spot as
  overriding member function away(p_x number) return number is
    member number;
  begin
    return p_x;
  end;
  constructor function spot(p_y number) return self as result is
  begin
    return;
  end;
end;",
    );

    assert_eq!(names(&scan, 5), ["P_X", "MEMBER"]);
    assert_eq!(names(&scan, 9), ["P_Y"]);
}

#[test]
fn types_cursors_and_exceptions_are_no_variables() {
    let scan = DeclarationScan::new(
        "function f_calc(p_a number, p_b in out nocopy varchar2 default 'x') return number is
  type t_rec is record (a number, b varchar2(10));
  cursor c_rows is select 1 from dual;
  e_bad exception;
  pragma exception_init(e_bad, -20001);
  c_limit constant pls_integer := 10;
  l_rec t_rec;
  l_id emp.id%type;
begin
  return p_a * 2;
end f_calc;",
    );

    assert_eq!(names(&scan, 10), ["P_A", "P_B", "C_LIMIT", "L_REC", "L_ID"]);
    assert_eq!(named(&scan, 10, "C_LIMIT").kind, DeclarationKind::Constant);
    assert_eq!(named(&scan, 10, "P_B").type_text.as_deref(), Some("VARCHAR2"));
    assert_eq!(named(&scan, 10, "L_ID").type_text.as_deref(), Some("EMP.ID%TYPE"));
}

#[test]
fn comments_and_strings_hold_no_code() {
    let scan = DeclarationScan::new(
        "procedure p is
  -- procedure fake is begin end;
  /* function g return number is begin return 1; end; */
  l_text varchar2(100) := q'[it's begin; end]';
  \"Mixed Case\" number;
begin
  l_text := 'end; begin';
  declare
    l_inner number;
  begin
    null;
  end;
  case when l_text is null then null; else null; end case;
end p;",
    );

    assert_eq!(scan.subprograms.len(), 1);
    assert_eq!(scan.subprograms[0].end_line, Some(14));
    assert_eq!(names(&scan, 7), ["L_TEXT", "Mixed Case"]);
    assert_eq!(names(&scan, 11), ["L_TEXT", "Mixed Case", "L_INNER"]);
}

#[test]
fn an_inner_block_shadows_a_name_only_while_it_runs() {
    let scan = DeclarationScan::new(
        "procedure p_shadow is
  x constant number := 1;
  l_outer number := 2;
begin
  declare
    x varchar2(20) := 'inner';
  begin
    l_outer := l_outer + 1;
  end;
  l_outer := x;
end p_shadow;",
    );

    assert_eq!(names(&scan, 8), ["L_OUTER", "X"]);
    assert_eq!(named(&scan, 8, "X").type_text.as_deref(), Some("VARCHAR2(20)"));
    assert_eq!(names(&scan, 10), ["X", "L_OUTER"]);
    assert_eq!(named(&scan, 10, "X").type_text.as_deref(), Some("NUMBER"));
    assert_eq!(named(&scan, 10, "X").kind, DeclarationKind::Constant);
}

#[test]
fn a_nested_subprogram_sees_the_block_around_it() {
    let scan = DeclarationScan::new(
        "procedure p_nested(p_n number) is
  l_a number := 1;
begin
  declare
    l_b number := 2;
    procedure show(p_v number) is
    begin
      dbms_output.put_line(p_v + l_b);
    end show;
  begin
    show(l_a);
  end;
  l_a := l_a + p_n;
end p_nested;",
    );

    assert_eq!(names(&scan, 8), ["P_V", "P_N", "L_A", "L_B"]);
    assert_eq!(names(&scan, 11), ["P_N", "L_A", "L_B"]);
    assert_eq!(names(&scan, 13), ["P_N", "L_A"]);
    assert!(scan.header_lines("SHOW").is_empty(), "nothing outside can call it");
}

#[test]
fn a_quoted_name_is_shadowed_only_by_the_same_name() {
    let scan = DeclarationScan::new(
        "procedure p_case is
  \"x\" number := 1;
  \"Y\" number := 2;
begin
  declare
    x varchar2(20) := 'upper';
    y varchar2(5) := 'y';
  begin
    null;
  end;
  null;
end p_case;",
    );

    assert_eq!(lookups(&scan, 9), ["\"x\"", "X", "Y"]);
    assert_eq!(lookups(&scan, 11), ["\"x\"", "\"Y\""]);
    assert_eq!(named(&scan, 9, "Y").type_text.as_deref(), Some("VARCHAR2(5)"));
    assert_eq!(named(&scan, 11, "Y").type_text.as_deref(), Some("NUMBER"));
}

#[test]
fn a_quoted_name_is_asked_for_quoted_and_shown_bare() {
    let scan = DeclarationScan::new(
        "package body pkg_quoted as
  \"g.Rate\" number := 0.2;
  procedure run(\"p.in\" number) is
    \"a.b\" number := 7;
    \"with space\" varchar2(10);
    l_plain number;
  begin
    for \"i.x\" in 1 .. 2 loop
      null;
    end loop;
  end run;
end pkg_quoted;",
    );

    assert_eq!(names(&scan, 9), ["p.in", "a.b", "with space", "L_PLAIN", "i.x"]);
    assert_eq!(
        lookups(&scan, 9),
        ["\"p.in\"", "\"a.b\"", "\"with space\"", "L_PLAIN", "\"i.x\""]
    );
    assert_eq!(package_names(&scan), ["g.Rate"]);
}

#[test]
fn a_specification_has_only_its_variables() {
    let scan = DeclarationScan::new(
        "package pkg_calc as
  g_spec_count pls_integer := 0;
  function add_tax(p_amount number) return number;
  procedure run(p_n pls_integer);
end pkg_calc;",
    );

    assert_eq!(package_names(&scan), ["G_SPEC_COUNT"]);
    assert_eq!(scan.declarations.len(), 1);
    assert!(scan.header_lines("RUN").is_empty());
}

// A division on a line of its own is where SQL*Plus runs a script.
#[test]
fn a_slash_on_its_own_line_ends_nothing() {
    let scan = DeclarationScan::new(
        "function f(p_a number) return number is
  l_half number;
begin
  l_half := p_a
/
2;
  return l_half;
end f;",
    );

    assert_eq!(scan.subprograms[0].end_line, Some(8));
    assert_eq!(names(&scan, 7), ["P_A", "L_HALF"]);
}

#[test]
fn a_trigger_shows_its_own_locals() {
    let scan = DeclarationScan::new(
        "trigger t_note before insert on note for each row
declare
  v_length number;
  procedure pad(p_by number) is
    l_pad number;
  begin
    v_length := v_length + p_by;
  end pad;
begin
  v_length := length(:new.note);
  for i in 1 .. 2 loop
    pad(i);
  end loop;
end;",
    );

    assert_eq!(names(&scan, 7), ["P_BY", "L_PAD", "V_LENGTH"]);
    assert_eq!(names(&scan, 10), ["V_LENGTH"]);
    assert_eq!(names(&scan, 12), ["V_LENGTH", "I"]);
    assert_eq!(package_names(&scan), [""; 0]);
}

#[test]
fn a_section_of_a_compound_trigger_shows_its_locals_and_the_triggers() {
    let scan = DeclarationScan::new(
        "trigger t_note for insert on note compound trigger
  g_rows number := 0;
  before number;
  before statement is
    v_first number;
  begin
    v_first := 1;
  end before statement;
  after each row is
    v_row number;
  begin
    g_rows := g_rows + 1;
  end after each row;
end t_note;",
    );

    assert_eq!(names(&scan, 7), ["G_ROWS", "BEFORE", "V_FIRST"]);
    assert_eq!(names(&scan, 12), ["G_ROWS", "BEFORE", "V_ROW"]);
}

#[test]
fn a_block_that_initializes_a_package_has_locals_and_the_package_its_variables() {
    let scan = DeclarationScan::new(
        "package body p as
  g_count number;
begin
  declare
    v_seed number;
  begin
    g_count := v_seed;
  end;
end p;",
    );

    assert_eq!(names(&scan, 7), ["V_SEED"]);
    assert_eq!(package_names(&scan), ["G_COUNT"]);
}

// Measured on 11.2 for this trigger: the last line of its line map is 3.
#[test]
fn a_trigger_whose_lines_count_from_its_block_is_told_by_its_last_line() {
    let scan = DeclarationScan::new(
        "trigger t_note
  after insert on note
  for each row
  -- a note

begin
  dbms_output.put_line('x');
end;
",
    );

    assert_eq!(scan.lines_before_block(3), 5);
    assert_eq!(scan.lines_before_block(8), 0);
    assert_eq!(DeclarationScan::new("trigger t").lines_before_block(1), 0);
}
