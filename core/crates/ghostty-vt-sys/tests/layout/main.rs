#![expect(
    clippy::expect_used,
    reason = "the helpers fail a test the way the test functions themselves do"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::mem::{align_of, offset_of, size_of};

use ghostty_vt_sys::*;
use serde_json::Value;

struct Layout {
    name: &'static str,
    size: usize,
    align: usize,
    fields: Vec<(&'static str, usize)>,
}

macro_rules! layouts {
    ($($name:ident { $($field:ident),* $(,)? }),* $(,)?) => {
        fn layouts() -> Vec<Layout> {
            vec![$(Layout {
                name: stringify!($name),
                size: size_of::<$name>(),
                align: align_of::<$name>(),
                fields: vec![$((stringify!($field), offset_of!($name, $field))),*],
            }),*]
        }
    };
}

include!("table.rs");

fn manifest() -> Value {
    // SAFETY: the library returns a NUL-terminated string that lives as long as the process.
    let json = unsafe { CStr::from_ptr(ghostty_type_json()) };
    serde_json::from_str(json.to_str().expect("the manifest is UTF-8")).expect("the manifest is JSON")
}

fn types(manifest: &Value) -> BTreeMap<String, Value> {
    serde_json::from_value(manifest["types"].clone()).expect("types is an object")
}

fn kind(info: &Value) -> &str {
    info["kind"].as_str().unwrap_or_default()
}

// bindgen appends an underscore to a field named after a Rust keyword, such as `ref`.
fn c_name<'a>(field: &'a str, json: &BTreeMap<String, Value>) -> &'a str {
    match field.strip_suffix('_') {
        Some(stripped) if !json.contains_key(field) => stripped,
        _ => field,
    }
}

#[test]
fn every_struct_and_union_has_the_linked_library_layout() {
    let manifest = manifest();
    assert_eq!(manifest["schema"], 1);
    assert_eq!(manifest["abi"]["pointer_size"], size_of::<*const u8>());
    let types = types(&manifest);
    let rust: BTreeMap<&str, Layout> = layouts().into_iter().map(|layout| (layout.name, layout)).collect();

    let mut checked = 0;
    for (name, info) in types
        .iter()
        .filter(|(_, info)| matches!(kind(info), "struct" | "union"))
    {
        let layout = rust
            .get(name.as_str())
            .unwrap_or_else(|| panic!("{name} is in the library but not the bindings"));
        assert_eq!(info["size"], layout.size, "size of {name}");
        assert_eq!(info["align"], layout.align, "alignment of {name}");

        let fields: BTreeMap<String, Value> =
            serde_json::from_value(info["fields"].clone()).unwrap_or_else(|_| panic!("{name} has fields"));
        let offsets: BTreeMap<&str, usize> = layout
            .fields
            .iter()
            .map(|(field, offset)| (c_name(field, &fields), *offset))
            .collect();
        assert_eq!(
            offsets.keys().copied().collect::<BTreeSet<_>>(),
            fields.keys().map(String::as_str).collect::<BTreeSet<_>>(),
            "fields of {name}"
        );
        for (field, field_info) in &fields {
            assert_eq!(
                field_info["offset"],
                offsets[field.as_str()],
                "offset of {name}.{field}"
            );
        }
        checked += 1;
    }
    assert!(checked > 60, "checked only {checked} types");
}

#[test]
fn every_enum_is_a_c_int() {
    let types = types(&manifest());
    let enums: Vec<_> = types.iter().filter(|(_, info)| kind(info) == "enum").collect();

    assert!(enums.len() > 80, "found only {} enums", enums.len());
    for (name, info) in enums {
        assert_eq!(info["underlying"], "i32", "{name}");
        assert_eq!(info["size"], size_of::<std::ffi::c_int>(), "{name}");
    }
}

#[test]
fn the_style_flags_match_the_library_bits() {
    let types = types(&manifest());
    let bits = &types["GhosttyStyleFlags"]["bits"];
    let mask = |field: &str| {
        let lsb = bits[field]["lsb"].as_u64().expect("lsb");
        let width = bits[field]["width"].as_u64().expect("width");
        GhosttyStyleFlags::try_from(((1u64 << width) - 1) << lsb).expect("fits in the flags")
    };

    assert_eq!(mask("bold"), GHOSTTY_STYLE_FLAG_BOLD);
    assert_eq!(mask("italic"), GHOSTTY_STYLE_FLAG_ITALIC);
    assert_eq!(mask("faint"), GHOSTTY_STYLE_FLAG_FAINT);
    assert_eq!(mask("blink"), GHOSTTY_STYLE_FLAG_BLINK);
    assert_eq!(mask("inverse"), GHOSTTY_STYLE_FLAG_INVERSE);
    assert_eq!(mask("invisible"), GHOSTTY_STYLE_FLAG_INVISIBLE);
    assert_eq!(mask("strikethrough"), GHOSTTY_STYLE_FLAG_STRIKETHROUGH);
    assert_eq!(mask("overline"), GHOSTTY_STYLE_FLAG_OVERLINE);
    assert_eq!(mask("underline"), GHOSTTY_STYLE_UNDERLINE_MASK);
    assert_eq!(bits["underline"]["lsb"], GHOSTTY_STYLE_UNDERLINE_SHIFT);
}

#[test]
fn the_table_lists_every_struct_in_the_bindings() {
    let declared: BTreeSet<&str> = include_str!("../../src/bindings.rs")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("pub struct ")
                .or_else(|| line.strip_prefix("pub union "))
        })
        .filter_map(|rest| rest.split_whitespace().next())
        .collect();
    let listed: BTreeSet<&str> = layouts().iter().map(|layout| layout.name).collect();

    assert_eq!(declared, listed, "run scripts/ghostty-vt/bindgen.sh");
}
