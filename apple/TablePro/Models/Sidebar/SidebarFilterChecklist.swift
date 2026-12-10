import Foundation

// Filter Databases and Filter Schemas read a check as "shown", as the value filter does. The stored
// filter stays a list of names, empty for "show everything", so a list that would hide every name is refused.
struct SidebarFilterChecklist: Equatable {
    let candidates: [String]
    let selection: Set<String>
    let isFiltering: Bool

    func isShown(_ name: String) -> Bool {
        !isFiltering || selection.contains(name)
    }

    // Nil when the visible names mix shown and hidden.
    func allShown(among visible: [String]) -> Bool? {
        let shown = visible.filter(isShown).count
        if shown == visible.count { return true }
        return shown == 0 ? false : nil
    }

    // The stored selection after the change, or nil when it would hide every name.
    func setting(_ name: String, shown: Bool) -> Set<String>? {
        var updated = base
        if shown {
            updated.insert(name)
        } else {
            updated.remove(name)
        }
        return normalized(updated)
    }

    // Select All shows every visible name; with every one already shown it leaves the filter as it is.
    func togglingAll(visible: [String]) -> Set<String>? {
        guard allShown(among: visible) != true else { return nil }
        return normalized(base.union(visible))
    }

    // A stored name not listed here (a system schema while system schemas are hidden) stays in the filter.
    private var base: Set<String> {
        isFiltering ? selection : selection.union(candidates)
    }

    private func normalized(_ updated: Set<String>) -> Set<String>? {
        let all = Set(candidates)
        if all.isSubset(of: updated) {
            return updated.subtracting(all).isEmpty ? [] : updated
        }
        return updated.isDisjoint(with: all) ? nil : updated
    }
}
