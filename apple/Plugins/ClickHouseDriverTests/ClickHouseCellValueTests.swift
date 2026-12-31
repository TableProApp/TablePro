//
//  ClickHouseCellValueTests.swift
//  TableProTests
//

import Foundation
import Testing

struct ClickHouseCellValueTests {
    private func misfit(_ text: String, _ declared: String) -> String? {
        let type = ClickHouseCellType(declared)
        return ClickHouseCellValue.item(text, of: type).flatMap { ClickHouseCellValue.misfit(in: $0, of: type)?.value }
    }

    @Test("The last value a type holds fits and the next one does not", arguments: [
        ("UInt8", ["0", "255", "+7", "007"], ["256", "-1"]),
        ("Int8", ["-128", "127"], ["-129", "128"]),
        ("UInt64", ["18446744073709551615"], ["18446744073709551616"]),
        ("Int64", ["-9223372036854775808"], ["-9223372036854775809", "9223372036854775808"]),
        ("Int128", ["170141183460469231731687303715884105727"], ["170141183460469231731687303715884105728"]),
        (
            "UInt256",
            ["115792089237316195423570985008687907853269984665640564039457584007913129639935"],
            ["115792089237316195423570985008687907853269984665640564039457584007913129639936"]
        ),
        ("Decimal(4, 2)", ["99.99", "-0.10", "1.500", "0012.5", "1e1", "150e-1", "0.000"], ["100", "1.239", "1e2", "15e-3"]),
        ("Decimal(3)", ["999", "1.0"], ["1000", "0.5"]),
        ("Float64", ["1e308", "inf", "-nan"], ["1e400", "-1e400"]),
        ("Float32", ["3.4028235e38"], ["1e39"]),
        ("Date", ["1970-01-01", "2024-02-29", "2024-2-9"], ["1969-12-31", "2149-06-07", "2023-02-29", "2024-13-01"]),
        ("Date32", ["1900-01-01", "2299-12-31"], ["1899-12-31", "2300-01-01", "1900-02-29"]),
        (
            "DateTime('UTC')",
            ["2024-01-01", "2024-01-01 23:59:59", "2024-01-01T10:00:00.0"],
            ["1960-01-01 00:00:00", "2107-01-01 00:00:00", "2024-01-01 24:00:00", "2024-01-01 10:60:00", "2024-01-01 10:00:00.5"]
        ),
        ("DateTime64(3, 'UTC')", ["2024-01-01 10:00:00.1230"], ["2024-01-01 10:00:00.1234", "2024-02-30 00:00:00"]),
        ("Time", ["-999:59:59"], ["1000:00:00", "10:61:00"]),
        ("Time64(3)", ["10:00:00.123"], ["10:00:00.1234"])
    ])
    func bounds(type: String, fitting: [String], refused: [String]) {
        for text in fitting {
            #expect(misfit(text, type) == nil, "\(text) in \(type)")
        }
        for text in refused {
            #expect(misfit(text, type) == text, "\(text) in \(type)")
        }
    }

    @Test("Text no rule reads is left to the server", arguments: [
        ("twelve", "UInt8"), ("1.5", "Int32"), ("", "Decimal(4, 2)"), (".", "Decimal(4, 2)"), ("1700000000", "DateTime"),
        ("2024-01-01T10:00:00Z", "DateTime"), ("today", "Date"), ("abc", "FixedString(2)"), ("300", "String"),
        ("[300", "Array(UInt8)"), ("[300] x", "Array(UInt8)"), ("(300)", "Array(UInt8)"), ("[['a']]", "Array(UInt8)"),
        ("(300,1)", "Tuple(UInt8)"), ("{'a':300}", "Map(String, UInt8)"), ("300", "AggregateFunction(sum, UInt8)")
    ])
    func unreadTextPasses(text: String, type: String) {
        #expect(misfit(text, type) == nil)
    }

    @Test("Each element is read as the server reads it", arguments: [
        ("[ 1 , '300' ]", "Array(UInt8)", "300"),
        ("[[1],[],[2,300]]", "Array(Array(UInt8))", "300"),
        ("['a,300]','it\\'s','it''s',null]", "Array(String)", "NULL"),
        ("[(1,'x'),(2,NULL)]", "Array(Tuple(`a, b` UInt8, c Enum8('x' = 1, ')' = 2)))", "NULL"),
        ("['2024-02-30']", "SimpleAggregateFunction(groupArrayArray, Array(Date))", "2024-02-30")
    ])
    func elements(text: String, type: String, refused: String) {
        #expect(misfit(text, type) == refused)
    }

    @Test("NULL fits where the element is Nullable, and nesting past the type is not read")
    func nullAndDepth() {
        #expect(misfit("[NULL]", "Array(LowCardinality(Nullable(String)))") == nil)
        #expect(misfit(String(repeating: "[", count: 200_000), "Array(Array(UInt8))") == nil)
    }
}
