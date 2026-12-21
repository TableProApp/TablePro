@testable import TableProSnowflakeCore
import Testing

struct SnowflakeRoutineReferenceTests {
    @Test("A lower-case name and one holding a dot or a quote reach GET_DDL as the catalog spells them")
    func quotesEachName() {
        #expect(SnowflakeRoutineReference.text(schema: "Sales", name: "add.one", argumentTypes: "(NUMBER, VARCHAR)")
            == "\"Sales\".\"add.one\"(NUMBER, VARCHAR)")
        #expect(SnowflakeRoutineReference.text(schema: nil, name: "a\"b", argumentTypes: "()") == "\"a\"\"b\"()")
    }
}
