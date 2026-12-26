use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// The target each source name goes with: the same name first, then the
/// only one left that `fold` makes the same. Two names left that fold
/// alike are two things, and neither is guessed at.
pub(super) fn pair<K: Eq + Hash>(source: &[K], target: &[K], fold: Option<&dyn Fn(&K) -> K>) -> Vec<Option<usize>> {
    let exact: HashMap<&K, usize> = target.iter().enumerate().map(|(at, name)| (name, at)).collect();
    let mut pairs: Vec<Option<usize>> = source.iter().map(|name| exact.get(name).copied()).collect();
    let Some(fold) = fold else {
        return pairs;
    };
    let taken: HashSet<usize> = pairs.iter().flatten().copied().collect();
    let mut left: HashMap<K, (Vec<usize>, Vec<usize>)> = HashMap::new();
    for (at, name) in source.iter().enumerate().filter(|(at, _)| pairs[*at].is_none()) {
        left.entry(fold(name)).or_default().0.push(at);
    }
    for (at, name) in target.iter().enumerate().filter(|(at, _)| !taken.contains(at)) {
        left.entry(fold(name)).or_default().1.push(at);
    }
    for (source, target) in left.into_values() {
        if let ([source], [target]) = (source.as_slice(), target.as_slice()) {
            pairs[*source] = Some(*target);
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired(source: &[&str], target: &[&str]) -> Vec<Option<usize>> {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<String>>();
        pair(
            &owned(source),
            &owned(target),
            Some(&|name: &String| name.to_lowercase()),
        )
    }

    #[test]
    fn the_exact_name_wins_over_one_in_another_case() {
        assert_eq!(paired(&["users", "Users"], &["Users", "users"]), [Some(1), Some(0)]);
        assert_eq!(paired(&["Users"], &["users"]), [Some(0)]);
    }

    #[test]
    fn an_ambiguous_name_is_not_guessed_at() {
        assert_eq!(paired(&["USERS"], &["Users", "users"]), [None]);
    }
}
