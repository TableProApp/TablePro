import Testing

import TableProUIModels

struct ConditionRowTests {
    @Test("A null test takes no value")
    func noValueForNullTests() {
        let row = ConditionRow(subject: .column("email"), arity: .none)
        #expect(row.operand == .none)
        #expect(row.offersOperatorChoice)
    }

    @Test("Between takes a lower and an upper bound")
    func betweenTakesARange() {
        let row = ConditionRow(subject: .column("age"), arity: .pair, comparesEquality: false, choices: ["1"])
        #expect(row.operand == .range)
    }

    @Test("An equality test on a column with known values picks one of them")
    func equalityOnKnownValuesIsAChoice() {
        let row = ConditionRow(subject: .column("status"), arity: .single, comparesEquality: true, choices: ["a", "b"])
        #expect(row.operand == .choice(["a", "b"]))
    }

    @Test("Known values do not turn a pattern test into a choice")
    func patternTestStaysText() {
        let row = ConditionRow(subject: .column("status"), arity: .single, comparesEquality: false, choices: ["a"])
        #expect(row.operand == .text)
    }

    @Test("An equality test with no known values is typed")
    func equalityWithoutValuesIsText() {
        let row = ConditionRow(subject: .column("name"), arity: .single, comparesEquality: true)
        #expect(row.operand == .text)
    }

    @Test("A clause is one field and has no operator or column")
    func clauseIsOneField() {
        let row = ConditionRow(subject: .clause, arity: .pair, comparesEquality: true, choices: ["a"])
        #expect(row.operand == .clause)
        #expect(!row.offersOperatorChoice)
        #expect(row.columnName == nil)
    }

    @Test("An any-column row searches by text with a fixed operator")
    func anyColumnIsText() {
        let row = ConditionRow(subject: .anyColumn, arity: .none)
        #expect(row.operand == .text)
        #expect(!row.offersOperatorChoice)
        #expect(row.columnName == nil)
    }

    @Test("A column row names its column")
    func columnRowNamesItsColumn() {
        #expect(ConditionRow(subject: .column("id"), arity: .single).columnName == "id")
    }
}
