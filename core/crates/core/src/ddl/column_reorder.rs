use super::DdlPlan;

// `compensation` is what puts the table right after `plan` stopped halfway. Each statement of it can run whether or not
// it is needed.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnReorder {
    pub plan: DdlPlan,
    pub compensation: DdlPlan,
}

// The columns to send to the end, in turn, where that is the only move an engine has. `None` when the two orders don't
// name the same columns.
pub fn columns_to_append<'a>(current: &[&str], wanted: &'a [String]) -> Option<&'a [String]> {
    let mut names: Vec<&str> = wanted.iter().map(String::as_str).collect();
    let mut held = current.to_vec();
    names.sort_unstable();
    held.sort_unstable();
    if names != held {
        return None;
    }
    let mut rest = current.iter();
    let kept = wanted
        .iter()
        .take_while(|name| rest.any(|column| column == name))
        .count();
    wanted.get(kept..)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURRENT: [&str; 4] = ["a", "b", "c", "d"];

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn appended(wanted: &[&str]) -> Option<Vec<String>> {
        columns_to_append(&CURRENT, &names(wanted)).map(<[String]>::to_vec)
    }

    #[test]
    fn the_longest_beginning_in_place_is_left_alone() {
        assert_eq!(appended(&["a", "c", "d", "b"]), Some(names(&["b"])));
        assert_eq!(appended(&["a", "c", "b", "d"]), Some(names(&["b", "d"])));
        assert_eq!(appended(&CURRENT), Some(Vec::new()));
    }

    #[test]
    fn appending_them_in_turn_gives_the_wanted_order() {
        for wanted in [["d", "c", "b", "a"], ["b", "a", "d", "c"], ["a", "c", "d", "b"]] {
            let mut order = names(&CURRENT);
            for name in appended(&wanted).unwrap() {
                order.retain(|column| *column != name);
                order.push(name);
            }
            assert_eq!(order, wanted);
        }
    }

    #[test]
    fn an_order_of_other_columns_is_none() {
        assert_eq!(appended(&["a", "b"]), None);
        assert_eq!(appended(&["a", "b", "c", "x"]), None);
    }
}
