use std::collections::HashMap;

// What the documents kept per scope share: a scope is the app's own key for a connection and database.

pub(crate) fn scopes<V>(kept: &HashMap<String, V>) -> Vec<String> {
    let mut scopes: Vec<String> = kept.keys().cloned().collect();
    scopes.sort();
    scopes
}

// What sits under the scopes that start with `from` goes under the same scopes of `to`, and stays under `from` too when
// `keep` says so. A scope `to` already holds stays as it is.
pub(crate) fn carry<V: Clone>(kept: &mut HashMap<String, V>, from: &str, to: &str, keep: bool) -> bool {
    if from == to {
        return false;
    }
    let found: Vec<String> = kept.keys().filter(|scope| scope.starts_with(from)).cloned().collect();
    let mut changed = false;
    for scope in found {
        let value = if keep {
            kept.get(&scope).cloned()
        } else {
            changed = true;
            kept.remove(&scope)
        };
        let target = format!("{to}{}", &scope[from.len()..]);
        if let Some(value) = value
            && !kept.contains_key(&target)
        {
            kept.insert(target, value);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(entries: &[(&str, u8)]) -> HashMap<String, u8> {
        entries
            .iter()
            .map(|(scope, value)| ((*scope).to_owned(), *value))
            .collect()
    }

    #[test]
    fn a_connections_scopes_move_to_its_new_key() {
        let mut document = kept(&[("file.main.", 1), ("file.other.", 2), ("files.main.", 3)]);

        assert!(carry(&mut document, "file.", "id.", false));

        assert_eq!(scopes(&document), ["files.main.", "id.main.", "id.other."]);
        assert!(!carry(&mut document, "file.", "id.", false));
    }

    #[test]
    fn a_copy_leaves_the_first_ones_and_nothing_is_written_over() {
        let mut document = kept(&[("team.main.", 1), ("team.other.", 2), ("id.main.", 9)]);

        assert!(carry(&mut document, "team.", "id.", true));

        assert_eq!(
            document,
            kept(&[("team.main.", 1), ("team.other.", 2), ("id.main.", 9), ("id.other.", 2)])
        );
        assert!(!carry(&mut document, "team.", "id.", true));
    }
}
