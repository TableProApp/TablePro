import Foundation
import TableProPluginKit
import Testing

// Measured on ClickHouse 26.3: `1.66` in an INSERT is stored as 1.6600000000000001. From 26.7 it is read exactly.
struct SQLExportClickHouseFloatTests {
    private func row(_ value: String, as type: String, server: String?, engine: String = "ClickHouse") -> String {
        SQLExportRowValueEncoder(
            columns: ["f"],
            columnTypeNames: [type],
            excludedColumnNames: [],
            databaseTypeId: engine,
            serverVersion: server,
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "\\'") }
        ).render([.text(value)])
    }

    @Test("A float an older server rounds is written as JSON", arguments: [
        ("1.66", "Float64", "JSONExtract('1.66', 'Float64')"),
        ("1e-20", "Nullable(Float32)", "JSONExtract('1e-20', 'Nullable(Float32)')"),
        ("1.66", "SimpleAggregateFunction(sum, Float64)", "JSONExtract('1.66', 'Float64')"),
        ("[1.66,nan,NULL,2]", "Array(Nullable(Float64))", "JSONExtract('[1.66,\"nan\",null,2.0]', 'Array(Nullable(Float64))')"),
        ("[[(1.66,2),(-inf,0)]]", "Polygon", "JSONExtract('[[[1.66,2.0],[\"-inf\",0.0]]]', 'Polygon')"),
        ("(1.66,2)", "Tuple(lat Float64, lon Float32)", "JSONExtract('[1.66,2.0]', 'Tuple(lat Float64, lon Float32)')")
    ])
    func roundedFloat(value: String, type: String, literal: String) {
        #expect(row(value, as: type, server: "26.6.2.1") == "  (\(literal))")
        #expect(row(value, as: type, server: nil) == "  (\(literal))")
        #expect(!row(value, as: type, server: "26.7.1.9").contains("JSONExtract"))
        #expect(!row(value, as: type, server: "26.6.2.1", engine: "PostgreSQL").contains("JSONExtract"))
    }

    @Test("Anything else is written as before", arguments: [
        ("2", "Float64", "2"),
        ("nan", "Float64", "'nan'"),
        ("1.66", "Decimal(10, 2)", "1.66"),
        ("1.66", "String", "'1.66'"),
        ("(1.66,'x')", "Tuple(Float64, String)", "'(1.66,\\'x\\')'"),
        ("{'a':1.66}", "Map(String, Float64)", "'{\\'a\\':1.66}'")
    ])
    func otherValues(value: String, type: String, literal: String) {
        #expect(row(value, as: type, server: "26.3.88.4") == "  (\(literal))")
    }
}
