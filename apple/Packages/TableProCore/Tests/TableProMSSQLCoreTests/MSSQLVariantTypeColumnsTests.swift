import TableProMSSQLCore
import Testing

struct MSSQLVariantTypeColumnsTests {
    @Test("Each row adds one type to each sql_variant column, a missing one included")
    func gathersByColumn() {
        var columns = MSSQLVariantTypeColumns(columns: [1, 3])
        columns.append { $0 == 1 ? "int|0|0|4|" : nil }
        columns.append { _ in "bit|0|0|1|" }
        #expect(columns.byColumn == [1: ["int|0|0|4|", "bit|0|0|1|"], 3: [nil, "bit|0|0|1|"]])
    }

    @Test("A result with no sql_variant column gathers nothing")
    func gathersNothing() {
        var columns = MSSQLVariantTypeColumns(columns: [])
        columns.append { _ in "int|0|0|4|" }
        #expect(columns.byColumn.isEmpty)
    }

    @Test("A stream's added columns come after its own, typed as the values they describe")
    func headerNamesTheAddedColumns() {
        let read = ["id", "v", "w"].map { MSSQLColumnDescriptor(name: $0, type: $0 == "id" ? .int : .sqlVariant) }
        guard case .header(let columns, let variantTypes) = MSSQLVariantTypeColumns(columns: [1, 2]).header(addedTo: read) else {
            Issue.record("not a header")
            return
        }
        #expect(columns.map(\.name) == ["id", "v", "w", "tablepro_variant_1", "tablepro_variant_2"])
        #expect(columns.suffix(2).map(\.type) == [.sqlVariant, .sqlVariant])
        #expect(variantTypes == [1: 3, 2: 4])
    }
}
