use std::collections::BTreeSet;

/// Kahn's order, taking the earliest ready position each step so an
/// order with nothing to fix stays as it came. `parents[i]` must come
/// before `i`. The positions a cycle leaves follow in their own order,
/// and are given apart as well.
pub(crate) fn stable_topological(parents: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let count = parents.len();
    let mut waiting: Vec<usize> = parents.iter().map(Vec::len).collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (child, list) in parents.iter().enumerate() {
        for &parent in list {
            children[parent].push(child);
        }
    }
    let mut ready: BTreeSet<usize> = (0..count).filter(|&position| waiting[position] == 0).collect();
    let mut order = Vec::with_capacity(count);
    while let Some(next) = ready.pop_first() {
        order.push(next);
        for &child in &children[next] {
            waiting[child] -= 1;
            if waiting[child] == 0 {
                ready.insert(child);
            }
        }
    }
    let placed: BTreeSet<usize> = order.iter().copied().collect();
    let stuck: Vec<usize> = (0..count).filter(|position| !placed.contains(position)).collect();
    order.extend(stuck.iter().copied());
    (order, stuck)
}
