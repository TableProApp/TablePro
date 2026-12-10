import Testing

import TableProUIModels

struct FilterBarModesTests {
    @Test("An engine with its own clause offers Conditions and the clause")
    func clauseEngineOffersBoth() {
        let modes = FilterBarModes(offersRawClause: true, usesKeyPattern: false)
        #expect(modes.available == [.conditions, .raw])
        #expect(modes.offersSwitch)
    }

    @Test("An engine without a clause offers Conditions only")
    func conditionsOnly() {
        let modes = FilterBarModes(offersRawClause: false, usesKeyPattern: false)
        #expect(modes.available == [.conditions])
        #expect(!modes.offersSwitch)
        #expect(modes.resolving(.raw) == .conditions)
    }

    @Test("A key pattern engine filters by pattern only")
    func patternOnly() {
        let modes = FilterBarModes(offersRawClause: true, usesKeyPattern: true)
        #expect(modes.available == [.pattern])
        #expect(modes.resolving(.conditions) == .pattern)
        #expect(modes.resolving(.raw) == .pattern)
    }

    @Test("An offered mode resolves to itself")
    func offeredModeStays() {
        let modes = FilterBarModes(offersRawClause: true, usesKeyPattern: false)
        #expect(modes.resolving(.raw) == .raw)
        #expect(modes.resolving(.pattern) == .conditions)
    }

    @Test("Match names every case once")
    func matchCases() {
        #expect(ConditionMatch.allCases == [.all, .any])
    }
}
