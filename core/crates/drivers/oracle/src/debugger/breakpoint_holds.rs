use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::unit::Unit;

// The lines a caller removes each breakpoint by, under the line it landed on. One sent at the start is held by the
// line it asked for, since its caller never learns where it landed; one set later, by the line it was told.
#[derive(Debug, Default)]
pub(super) struct BreakpointHolds {
    holders: HashMap<Unit, BTreeMap<u32, BTreeSet<u32>>>,
}

impl BreakpointHolds {
    pub(super) fn hold(&mut self, landed: u32, unit: &Unit, by: u32) {
        let lines = self.holders.entry(unit.clone()).or_default();
        lines.entry(landed).or_default().insert(by);
    }

    // A breakpoint that waits for its unit lands again once the unit loads, maybe on a later line.
    pub(super) fn move_to(&mut self, from: u32, to: u32, unit: &Unit) {
        let Some(lines) = self.holders.get_mut(unit) else {
            return;
        };
        if let Some(held) = lines.remove(&from) {
            lines.entry(to).or_default().extend(held);
        }
    }

    pub(super) fn drop_line(&mut self, landed: u32, unit: &Unit) {
        if let Some(lines) = self.holders.get_mut(unit) {
            lines.remove(&landed);
        }
    }

    // Where the breakpoint `line` names landed, once no other line holds it. None while one still does.
    pub(super) fn release(&mut self, line: u32, unit: &Unit) -> Option<u32> {
        let Some(lines) = self.holders.get_mut(unit) else {
            return Some(line);
        };
        let held = lines.iter_mut().find(|(_, held)| held.contains(&line));
        let Some((landed, held)) = held.map(|(landed, held)| (*landed, held)) else {
            lines.remove(&line);
            return Some(line);
        };
        held.remove(&line);
        if !held.is_empty() {
            return None;
        }
        lines.remove(&landed);
        Some(landed)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::debug::DebugUnitKind;

    use super::*;

    #[test]
    fn a_line_two_breakpoints_landed_on_is_released_by_the_last() {
        let unit = Unit::new("PROBE", "P", DebugUnitKind::Procedure);
        let mut holds = BreakpointHolds::default();
        holds.hold(5, &unit, 3);
        holds.hold(5, &unit, 5);

        assert_eq!(holds.release(3, &unit), None);
        assert_eq!(holds.release(5, &unit), Some(5));
        assert_eq!(holds.release(9, &unit), Some(9), "a line nobody holds names itself");
    }

    #[test]
    fn a_breakpoint_that_moved_is_still_found_by_the_line_it_was_asked_for() {
        let unit = Unit::new("PROBE", "P", DebugUnitKind::Procedure);
        let mut holds = BreakpointHolds::default();
        holds.hold(4, &unit, 3);
        holds.move_to(4, 6, &unit);

        assert_eq!(holds.release(3, &unit), Some(6));
        holds.hold(7, &unit, 7);
        holds.drop_line(7, &unit);
        assert_eq!(holds.release(7, &unit), Some(7));
    }
}
