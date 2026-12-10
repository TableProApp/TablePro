import Foundation
@testable import TableProTabular
import TableProTabularIO
import Testing

struct TabularRaggedRowsTests {
    @Test("The rows counted as ragged are the ones with a field count other than the first row's, header left out")
    func raggedKeys() async throws {
        let source = try await TabularTableTests.delimitedSource("id,name,total\n1,Ada,10\n2,Grace\n3,Alan,8,extra\n4,Edsger,40\n")
        #expect(source.raggedRowCount == 2)
        #expect(source.raggedRows(in: 0..<source.rowCount) == [2, 3])
        let table = TabularTable(source: source, usesFirstRowAsHeader: true)
        #expect(try await TabularRaggedRows.keys(in: table) == [2, 3])
    }

    @Test("A deleted ragged row is no longer reported")
    func deletedRowsLeave() async throws {
        let source = try await TabularTableTests.delimitedSource("id,name\n1,Ada\n2\n3\n")
        var table = TabularTable(source: source, usesFirstRowAsHeader: true)
        table.deleteRows(keys: [2])
        #expect(try await TabularRaggedRows.keys(in: table) == [3])
    }

    @Test("Merging adds the separator only between two values")
    func mergedText() {
        #expect(TabularColumnSplit.mergedText("Ada", "Lovelace", separator: " ") == "Ada Lovelace")
        #expect(TabularColumnSplit.mergedText("Ada", "", separator: " ") == "Ada")
        #expect(TabularColumnSplit.mergedText("", "Lovelace", separator: ", ") == "Lovelace")
    }
}
