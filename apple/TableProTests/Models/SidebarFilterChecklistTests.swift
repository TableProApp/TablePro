@testable import TablePro
import Testing

struct SidebarFilterChecklistTests {
    private let names = ["public", "reporting", "staging"]

    @Test("With no filter every name reads as shown, so the first uncheck hides only that one")
    func firstUncheckHidesOne() {
        let list = SidebarFilterChecklist(candidates: names, selection: [], isFiltering: false)

        #expect(names.allSatisfy { list.isShown($0) })
        #expect(list.setting("reporting", shown: false) == ["public", "staging"])
    }

    @Test("Checking the last hidden name clears the filter")
    func checkingEverythingClearsTheFilter() {
        let list = SidebarFilterChecklist(candidates: names, selection: ["public", "staging"], isFiltering: true)

        #expect(!list.isShown("reporting"))
        #expect(list.setting("reporting", shown: true) == [])
    }

    @Test("Unchecking the last shown name is refused rather than hiding everything")
    func lastShownStays() {
        let list = SidebarFilterChecklist(candidates: names, selection: ["public"], isFiltering: true)

        #expect(list.setting("public", shown: false) == nil)
    }

    @Test("Select All reads mixed while some are hidden and shows the visible ones")
    func selectAll() {
        let list = SidebarFilterChecklist(candidates: names, selection: ["public"], isFiltering: true)

        #expect(list.allShown(among: names) == nil)
        #expect(list.togglingAll(visible: names) == [])
        #expect(list.togglingAll(visible: ["reporting"]) == ["public", "reporting"])
        #expect(SidebarFilterChecklist(candidates: names, selection: [], isFiltering: false)
            .togglingAll(visible: names) == nil)
    }

    @Test("A stored name the list does not show, such as a hidden system schema, survives a change")
    func hiddenMembersSurvive() {
        let list = SidebarFilterChecklist(candidates: ["public", "reporting"], selection: ["pg_catalog"], isFiltering: false)

        #expect(list.setting("reporting", shown: false) == ["pg_catalog", "public"])
    }
}
