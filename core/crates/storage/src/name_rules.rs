// The rules names follow, a connection's, a group's and a tag's, and how a place that holds a name twice settles it,
// shared so they cannot drift apart.

use std::collections::{BTreeMap, HashSet};

use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameFault {
    Empty,
    ControlCharacter,
}

// `value` as `shown` gives it, when it is a name a menu, a row and a section title can all show.
pub(crate) fn checked(value: &str) -> Result<String, NameFault> {
    let name = shown(value);
    if name.is_empty() {
        return Err(NameFault::Empty);
    }
    // A typed name is refused for one rather than shown with a space.
    if value.trim().chars().any(char::is_control) {
        return Err(NameFault::ControlCharacter);
    }
    Ok(name)
}

// A stored name is never refused for what macOS let the user type.
pub(crate) fn cleaned(value: &str) -> String {
    let name = shown(value);
    if !name.is_empty() {
        return name;
    }
    // macOS accepts a group name made only of invisible characters.
    // Give it something to show rather than drop the group.
    let raw: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    raw.trim().chars().flat_map(char::escape_default).collect()
}

// A name as the list shows it: characters that show as nothing dropped, control characters and every other space as
// a plain space, no blanks around it, and each letter in its composed form. Two names that read the same have the same
// form, so one cannot pass for the other.
pub fn shown(value: &str) -> String {
    let visible: String = value
        .chars()
        .filter(|c| !tablepro_core::unicode_blank::is_default_ignorable(*c))
        .map(|c| if c.is_control() || c.is_whitespace() { ' ' } else { c })
        .collect();
    visible.trim().nfc().collect()
}

// `<name> (2)`, `<name> (3)` and on, the first that nobody in the place holds. A local write takes it; a pull settles
// by `numbered_names`.
pub(crate) fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut number: u64 = 2;
    loop {
        let candidate = format!("{name} ({number})");
        if !taken(&candidate) {
            return candidate;
        }
        number += 1;
    }
}

// `Ops` for `Ops (2)`. Only a number `numbered_names` could have written puts a name in another's group, so `Ops (1)`
// and `Ops (02)` stay names of their own.
pub(crate) fn unnumbered(name: &str) -> &str {
    let Some((stem, number)) = name.strip_suffix(')').and_then(|rest| rest.rsplit_once(" (")) else {
        return name;
    };
    let digits = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    let from_two = !number.starts_with('0') && number != "1";
    if digits && from_two { stem } else { name }
}

// A pull that brings a record into a group of names holding one name twice numbers the whole group (core ADR 0083,
// 0098). A device can't tell a number this gave from one a person typed, and a number given on an earlier page or by
// another device has to count, or the copy collides again. `ranked` is one place's records in the order that keeps a
// name, and `fold` is how the place compares names. The group of `<name>` is every name `unnumbered` takes to it; the
// first named `<name>` itself keeps it and the others take `(2)`, `(3)` and on in rank order, each with its own
// spelling. A group with no collision, or with nothing `arriving` in it, keeps the names it has. Returns each record
// whose name changes.
pub fn numbered_names<K: Copy>(
    ranked: &[(K, &str)],
    fold: impl Fn(&str) -> String,
    arriving: impl Fn(K) -> bool,
) -> Vec<(K, String)> {
    let mut groups: BTreeMap<String, Vec<(K, &str)>> = BTreeMap::new();
    for &(key, name) in ranked {
        groups.entry(fold(unnumbered(name))).or_default().push((key, name));
    }
    let mut renamed = Vec::new();
    for members in groups.into_values() {
        let mut seen = HashSet::new();
        let collides = !members.iter().all(|(_, name)| seen.insert(fold(name)));
        if !collides || !members.iter().any(|(key, _)| arriving(*key)) {
            continue;
        }
        let keeper = members.iter().position(|(_, name)| unnumbered(name) == *name);
        let mut number: u64 = 2;
        for (at, (key, name)) in members.into_iter().enumerate() {
            if Some(at) == keeper {
                continue;
            }
            let numbered = format!("{} ({number})", unnumbered(name));
            number += 1;
            if numbered != name {
                renamed.push((key, numbered));
            }
        }
    }
    renamed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_name_drops_what_cannot_be_seen() {
        for lookalike in [
            "production",
            " production ",
            "production\u{a0}",
            "pro\u{200b}duction",
            "\u{feff}production",
            "production\u{2060}\t",
        ] {
            assert_eq!(shown(lookalike), "production", "{lookalike:?}");
        }
        assert_eq!(shown("prod\nuction"), "prod uction");
    }

    #[test]
    fn a_shown_name_has_one_space_and_one_form_of_each_letter() {
        for lookalike in [
            "staging\u{a0}db",
            "staging\u{2007}db",
            "staging\u{3000}db",
            "staging\u{2028}db",
        ] {
            assert_eq!(shown(lookalike), "staging db", "{lookalike:?}");
        }
        assert_eq!(shown("Cafe\u{301} prod"), "Caf\u{e9} prod");
        assert_eq!(shown("Caf\u{e9} prod"), "Caf\u{e9} prod");
    }

    #[test]
    fn a_name_is_trimmed_and_checked_in_characters() {
        assert_eq!(checked("  Work "), Ok("Work".to_owned()));
        assert_eq!(checked("éééé"), Ok("éééé".to_owned()));
        assert_eq!(checked("e\u{301}e\u{301}e\u{301}e\u{301}"), Ok("\u{e9}".repeat(4)));
        assert_eq!(checked(" \t "), Err(NameFault::Empty));
        assert_eq!(checked("\u{200b}"), Err(NameFault::Empty));
        assert_eq!(checked("a\nb"), Err(NameFault::ControlCharacter));
    }

    #[test]
    fn a_checked_name_drops_what_cannot_be_seen() {
        assert_eq!(checked("pr\u{200b}od\u{feff}"), Ok("prod".to_owned()));
        assert_eq!(checked("a\u{a0}b"), Ok("a b".to_owned()));
    }

    #[test]
    fn a_stored_name_loses_control_characters() {
        assert_eq!(cleaned("Work\tHome\n"), "Work Home");
        assert_eq!(cleaned("abcdef"), "abcdef");
        assert_eq!(cleaned(" \u{7} "), "");
        assert_eq!(cleaned("pro\u{200b}d\u{a0}x"), "prod x");
    }

    #[test]
    fn only_a_number_a_collision_can_give_makes_a_name_numbered() {
        assert_eq!(unnumbered("Ops (2)"), "Ops");
        assert_eq!(unnumbered("Ops (12)"), "Ops");
        assert_eq!(unnumbered("Ops (2) (3)"), "Ops (2)");
        for own in [
            "Ops", "Ops (1)", "Ops (02)", "Ops (0)", "Ops (+2)", "Ops (2x)", "Ops ()", "Ops (x)", "Ops(2)", "(2)",
            "Ops (2",
        ] {
            assert_eq!(unnumbered(own), own, "{own:?}");
        }
    }

    #[test]
    fn a_collision_numbers_its_whole_group_in_the_order_given() {
        let exact = |name: &str| name.to_owned();
        let ranked = [(1, "Ops (2)"), (2, "Ops"), (3, "Ops"), (4, "Ops (2)"), (5, "Other")];
        assert_eq!(
            numbered_names(&ranked, exact, |_| true),
            [(3, "Ops (3)".to_owned()), (4, "Ops (4)".to_owned())],
            "the first named Ops keeps it, the rest number from 2 in order and one already right is left"
        );
        assert!(
            numbered_names(&[(1, "Postgres"), (2, "Postgres (5432)")], exact, |_| true).is_empty(),
            "a group with no collision keeps its numbers"
        );
        assert!(
            numbered_names(&[(1, "Ops"), (2, "Ops")], exact, |_| false).is_empty(),
            "a collision nothing arriving is in is left alone"
        );
        assert_eq!(
            numbered_names(&[(1, "Ops (3)"), (2, "Ops (3)")], exact, |_| true),
            [(1, "Ops (2)".to_owned())],
            "with no plain name the group numbers from 2"
        );
        assert_eq!(
            numbered_names(
                &[(1, "Reports"), (2, "reports"), (3, "REPORTS (2)")],
                str::to_lowercase,
                |_| true
            ),
            [(2, "reports (2)".to_owned()), (3, "REPORTS (3)".to_owned())],
            "each keeps its own spelling"
        );
    }

    #[test]
    fn a_stored_invisible_name_is_visible_without_accepting_a_new_one() {
        assert_eq!(cleaned(" \u{200b}\u{feff} "), "\\u{200b}\\u{feff}");
        assert_eq!(checked("\u{200b}\u{feff}"), Err(NameFault::Empty));
        assert_eq!(cleaned(" \t\n "), "");
    }
}
