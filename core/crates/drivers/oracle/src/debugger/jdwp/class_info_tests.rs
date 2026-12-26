use super::super::packet::{IdSizes, Writer};
use super::super::recording;
use super::*;

const SIZES: IdSizes = IdSizes::ORACLE;

#[test]
fn recorded_methods_list_overloads_with_their_types() {
    let body = recording::body(recording::METHODS_REPLY);
    let methods = Method::read_list(Reader::new(&body, SIZES)).unwrap();

    let named: Vec<_> = methods.iter().map(|method| (method.id, method.name.as_str())).collect();
    assert_eq!(named, [(3, "<clinit>"), (4, "ADD_TAX"), (5, "RUN"), (6, "ADD_TAX")]);
    assert_eq!(methods[1].argument_types(), ["NUMBER"]);
    assert_eq!(methods[3].argument_types(), ["NUMBER", "NUMBER"]);
}

// ADD_TAX has code on lines 3, 5, 6, 7 and 8.
#[test]
fn a_recorded_line_table_maps_lines_and_indexes() {
    let body = recording::body(recording::LINE_TABLE_REPLY);
    let table = LineTable::read(Reader::new(&body, SIZES)).unwrap();

    assert_eq!(table.first_index(), Some(3));
    assert_eq!(table.line_at(6), Some(6));
    assert_eq!(table.line_at(4), Some(3));
    assert_eq!(table.line_at(2), None);
    assert_eq!(table.at_or_after(4), Some((5, 5)));
    assert_eq!(table.at_or_after(9), None);
    assert!(table.covers(4) && !table.covers(9) && !table.covers(2));
}

#[test]
fn a_unit_without_debug_information_has_no_lines() {
    let table = LineTable::default();
    assert_eq!(table.first_index(), None);
    assert_eq!(table.at_or_after(1), None);
    assert!(!table.covers(1));
}

fn slots(arguments: i32, rows: &[(i64, &str, i32, i32)]) -> Result<Vec<Slot>, JdwpError> {
    let mut writer = Writer::new(SIZES);
    writer.i32(arguments);
    writer.count(rows.len());
    for (start, name, length, slot) in rows {
        writer.i64(*start);
        writer.string(name);
        writer.string("L$Oracle/Builtin/NUMBER;");
        writer.i32(*length);
        writer.i32(*slot);
    }
    Slot::read_table(Reader::new(&writer.data, SIZES))
}

// RUN declares its loop index on line 13, for three lines.
#[test]
fn a_slot_is_visible_only_where_it_lives() {
    let table = slots(1, &[(9, "P_N", 9, 0), (9, "_return", 1, 1), (13, "I", 3, 2)]).unwrap();

    let arguments: Vec<bool> = table.iter().map(|slot| slot.is_argument).collect();
    assert_eq!(arguments, [true, false, false]);
    assert!(table[0].is_visible_at(17));
    assert!(!table[1].is_visible_at(9));
    let index: Vec<bool> = [9, 13, 15, 16].map(|line| table[2].is_visible_at(line)).to_vec();
    assert_eq!(index, [false, true, true, false]);
}

#[test]
fn lists_a_peer_made_up_are_refused() {
    let most = i32::MAX.to_be_bytes();
    assert_eq!(Method::read_list(Reader::new(&most, SIZES)), Err(JdwpError::Malformed));
    assert_eq!(Field::read_list(Reader::new(&most, SIZES)), Err(JdwpError::Malformed));
    assert_eq!(slots(0, &[(i64::MAX, "X", 5, 0)]), Err(JdwpError::Malformed));
    assert_eq!(slots(0, &[(1, "X", -5, 0)]), Err(JdwpError::Malformed));
    let last = slots(0, &[(i64::MAX - 1, "X", 1, 0)]).unwrap();
    assert!(last[0].is_visible_at(i64::MAX - 1) && !last[0].is_visible_at(0));

    let mut lines = Writer::new(SIZES);
    lines.i64(1);
    lines.i64(2);
    lines.i32(-5);
    assert_eq!(
        LineTable::read(Reader::new(&lines.data, SIZES)),
        Err(JdwpError::Malformed)
    );
}

#[test]
fn a_value_has_the_shape_of_its_wrapper() {
    let field = |id, name: &str, is_static| Field {
        id,
        name: name.to_owned(),
        signature: String::new(),
        is_static,
    };
    assert_eq!(
        ValueShape::of(&[field(1, "_value", false), field(2, "_canBeNull", false)]),
        ValueShape::Scalar { value: 1 }
    );
    let record = [
        field(3, "A", false),
        field(4, "B", false),
        field(5, "_type", false),
        field(6, "C", true),
    ];
    assert_eq!(
        ValueShape::of(&record),
        ValueShape::Record {
            members: record[..2].to_vec()
        }
    );
    assert_eq!(
        ValueShape::of(&[field(7, "_values", false), field(10, "_type", true)]),
        ValueShape::Collection { values: 7 }
    );
    assert_eq!(ValueShape::of(&[]), ValueShape::Opaque);
}
