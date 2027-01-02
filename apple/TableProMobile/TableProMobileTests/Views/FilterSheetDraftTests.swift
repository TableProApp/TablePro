@testable import TableProMobile
import TableProModels
import TableProUIModels
import Testing

struct FilterSheetDraftTests {
    private static let status = TableFilter(columnName: "status", filterOperator: .equal, value: "Shipped")
    private static let total = TableFilter(columnName: "total", filterOperator: .greaterThan, value: "100")

    @Test("Match Any applies the conditions with OR")
    func matchAnyAppliesOr() {
        var draft = FilterSheetDraft(filters: [Self.status, Self.total], logicMode: .and, offersClause: false)
        #expect(draft.match == .all)
        draft.match = .any
        let applied = draft.applied
        #expect(applied.logicMode == .or)
        #expect(applied.filters.map(\.columnName) == ["status", "total"])
    }

    @Test("Every condition switched off still applies, as no filter, and keeps the conditions")
    func allOffApplies() {
        var off = Self.status
        off.isEnabled = false
        let draft = FilterSheetDraft(filters: [off], logicMode: .and, offersClause: false)
        #expect(draft.canApply)
        #expect(draft.applied.filters.count == 1)
        #expect(!(draft.applied.filters.first?.isEnabled ?? true))
    }

    @Test("An enabled condition with no value cannot be applied alone")
    func emptyConditionBlocksApply() {
        let draft = FilterSheetDraft(
            filters: [TableFilter(columnName: "status", filterOperator: .equal, value: "")], logicMode: .and,
            offersClause: false
        )
        #expect(!draft.canApply)
    }

    @Test("The SQL clause applies alone, trimmed, and the conditions survive a switch back")
    func clauseAppliesAlone() {
        var draft = FilterSheetDraft(filters: [Self.status], logicMode: .or, offersClause: true)
        draft.mode = .raw
        draft.clause = "  total > 100 \n"
        let applied = draft.applied
        #expect(applied.filters.count == 1)
        #expect(applied.filters.first?.columnName == TableFilter.rawSQLColumn)
        #expect(applied.filters.first?.rawSQL == "total > 100")
        #expect(applied.logicMode == .and)
        draft.mode = .conditions
        #expect(draft.applied.filters.map(\.columnName) == ["status"])
    }

    @Test("A clause applies only as one condition", arguments: [
        "id = 1 -- note",
        "id = 1 # note",
        "name = 'a",
        "(id = 1",
        "id = 1; SELECT 2",
    ])
    func clauseIsOneCondition(clause: String) {
        var draft = FilterSheetDraft(filters: [], logicMode: .and, offersClause: true, databaseType: .mysql)
        draft.mode = .raw
        draft.clause = clause
        #expect(draft.refusesClause)
        #expect(!draft.canApply)
        draft.clause = "id = 1 AND (name = 'a;b' OR name = '--')"
        #expect(!draft.refusesClause)
        #expect(draft.canApply)
    }

    @Test("An applied clause reopens in SQL mode")
    func clauseReopensInSQLMode() {
        let raw = TableFilter(columnName: TableFilter.rawSQLColumn, rawSQL: "id = 1")
        let draft = FilterSheetDraft(filters: [raw], logicMode: .and, offersClause: true)
        #expect(draft.mode == .raw)
        #expect(draft.clause == "id = 1")
        #expect(draft.conditions.isEmpty)
    }

    @Test("Where no clause is offered, the sheet opens on the conditions and never applies one")
    func clauseNotOffered() {
        let raw = TableFilter(columnName: TableFilter.rawSQLColumn, rawSQL: "id = 1")
        var draft = FilterSheetDraft(filters: [raw], logicMode: .and, offersClause: false)
        #expect(!draft.modes.offersSwitch)
        #expect(draft.mode == .conditions)
        draft.mode = .raw
        #expect(draft.mode == .conditions)
        #expect(draft.applied.filters.isEmpty)
    }

    @Test("A clause typed before Safe Mode left Off is not applied once the sheet stops offering it")
    func clauseWithdrawnWhileOpen() {
        var draft = FilterSheetDraft(filters: [Self.status], logicMode: .and, offersClause: true)
        draft.mode = .raw
        draft.clause = "total > 100"
        draft.modes = FilterBarModes(offersRawClause: false, usesKeyPattern: false)
        #expect(draft.mode == .conditions)
        #expect(!draft.applied.filters.contains { $0.columnName == TableFilter.rawSQLColumn })
        #expect(draft.applied.filters.map(\.columnName) == ["status"])
    }

    @Test("A blank clause cannot be applied")
    func blankClause() {
        var draft = FilterSheetDraft(filters: [], logicMode: .and, offersClause: true)
        draft.mode = .raw
        draft.clause = "   "
        #expect(!draft.canApply)
    }

    @Test("Remove Condition takes out that condition alone, and a late edit of it brings nothing back")
    func removeCondition() {
        var draft = FilterSheetDraft(filters: [Self.status, Self.total], logicMode: .and, offersClause: false)
        draft.removeCondition(id: Self.status.id)
        #expect(draft.conditions.map(\.id) == [Self.total.id])

        var late = Self.status
        late.value = "Pending"
        draft.update(late)
        #expect(draft.applied.filters.map(\.columnName) == ["total"])
    }

    @Test("An edit reaches the condition it was made on")
    func updateCondition() {
        var draft = FilterSheetDraft(filters: [Self.status, Self.total], logicMode: .and, offersClause: false)
        var edited = Self.total
        edited.value = "250"
        draft.update(edited)
        #expect(draft.conditions.map(\.value) == ["Shipped", "250"])
    }
}
