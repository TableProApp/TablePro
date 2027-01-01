//
//  ClickHouseCellValueTests.swift
//  TableProTests
//

import Foundation
import Testing

struct ClickHouseCellValueTests {
    private func misfit(_ text: String, _ declared: String, server: String = "26.8.81.5") -> String? {
        let type = ClickHouseCellType(declared, server: ClickHouseServerVersion(server))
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
        (
            "Date",
            ["1970-01-01", "2024-02-29", "2024-2-9", "2024/01/05", "20240105", "2024-01-05 00:00:00"],
            ["1969-12-31", "2149-06-07", "2023-02-29", "2024-13-01", "0000-00-00", "2024/02/30", "20240230", "2024-01-05 10:00:00"]
        ),
        ("Date32", ["0000-01-01", "9999-12-31"], ["1900-02-29", "2024-00-01"]),
        (
            "DateTime('UTC')",
            ["2024-01-01", "2024-01-01 23:59:59", "2024-01-01T10:00:00.0"],
            ["1960-01-01 00:00:00", "2107-01-01 00:00:00", "2024-01-01 24:00:00", "2024-01-01 10:60:00", "2024-01-01 10:00:00.5"]
        ),
        (
            "DateTime('UTC')",
            ["1970-01-01", "1970-01-01 00:00:00", "2106-02-07T06:28:15"],
            ["1969-12-31 23:59:59", "2106-02-07 06:28:16", "2106-02-08"]
        ),
        (
            "Nullable(DateTime('America/New_York'))",
            ["1969-12-31 19:00:00", "1970-01-01", "2106-02-07 01:28:15.0"],
            ["1969-12-31", "1969-12-31 18:59:59", "1969-12-30 23:59:59", "2106-02-07 01:28:16"]
        ),
        (
            "DateTime('Asia/Tokyo')",
            ["1970-01-01 09:00:00", "1970-01-01 09:00", "2106-02-07 15:28:15"],
            ["1970-01-01 00:00:00", "1970-1-1 08:59:59", "2106-02-07 15:28:16"]
        ),
        (
            "DateTime",
            ["1969-12-31 12:00:00", "2106-02-07 20:28:15"],
            ["1969-12-30 23:59:59", "2106-02-08 00:00:00"]
        ),
        (
            "DateTime64(3, 'UTC')",
            ["2024-01-01 10:00:00.1230", "0001-01-01 00:00:00"],
            ["2024-01-01 10:00:00.1234", "2024-02-30 00:00:00", "0000-12-31 10:00:00"]
        ),
        (
            "UUID",
            ["a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11", "A0EEBC999C0B4EF8BB6D6BB9BD380A11"],
            ["zzeebc99-9c0b-4ef8-bb6d-6bb9bd380a11"]
        ),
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

    @Test("A date past 2299 or before 1900 fits from the release that widened its type", arguments: [
        ("Date32", "26.7.1", "26.8.1"), ("DateTime64(3)", "26.6.9", "26.7.1"), ("Array(Date32)", "25.8.2", "27.1.1")
    ])
    func rangeFollowsTheServer(type: String, narrow: String, wide: String) {
        for day in ["1899-12-31", "2300-01-01"] {
            let text = type.hasPrefix("Array") ? "['\(day)']" : day
            #expect(misfit(text, type, server: narrow) == day)
            #expect(misfit(text, type, server: wide) == nil)
        }
        #expect(misfit("1900-01-01", "Date32", server: "25.8.2") == nil)
    }

    // Measured on 26.3 and 26.8. The older one reads each number as seconds, or as ticks of the column's precision.
    @Test("A number or a short date in a time column fits only where the server stores that time", arguments: [
        ("DateTime('UTC')", "26.8.1", ["4294967295", "1700000000000", "1970", "2106-02", "20240105", "20240105101010", "19700101T000000"],
         ["4294967296", "5000000000", "5000000000000", "1700000000123", "1960", "1960-01", "2106-03", "19600101", "21060208",
          "19600105101010", "20240105 250000", "19600105 10:00:00", "300000-01-01 00:00:00", "12345678901"]),
        ("DateTime('UTC')", "26.3.1", ["4294967295", "12345"],
         ["4294967296", "1700000000000", "20240105", "20240105101010", "12345678901"]),
        ("DateTime64(3, 'UTC')", "26.8.1", ["5000000000", "1700000000123", "1700000000123000", "5000000000.5", "1960-01", "18500101"],
         ["1700000000123456", "300000-01-01", "00000101", "12345678901"]),
        ("DateTime64(3, 'UTC')", "26.3.1", ["5000000000", "1700000000123", "5000000000.5", "-2208988800"],
         ["17000000000", "1700000000123000", "20240105", "20240105.5", "20240105101010", "-2208988801"]),
        ("DateTime64(6, 'UTC')", "26.3.1", ["1700000000123456"], ["1700000000123"]),
        ("DateTime64(0, 'UTC')", "26.3.1", ["1700000000"], ["17000000000"])
    ])
    func numbersInTimes(type: String, server: String, fitting: [String], refused: [String]) {
        for text in fitting {
            #expect(misfit(text, type, server: server) == nil, "\(text) in \(type) on \(server)")
        }
        for text in refused {
            #expect(misfit(text, type, server: server) == text, "\(text) in \(type) on \(server)")
        }
    }

    @Test("A time with an offset is compared by its own instant", arguments: [
        ("1970-01-01T00:00:00Z", true), ("1970-01-01T00:00:00.000Z", true), ("1969-12-31 19:00:00-05:00", true),
        ("1970-01-01 00:00:00+05:00", false), ("2106-02-07 06:28:15-0500", false), ("2106-02-07 09:28:15+05", true),
        ("2024-01-01T10:00:00.123Z", false)
    ])
    func offsets(text: String, fits: Bool) {
        for type in ["DateTime", "DateTime('UTC')", "DateTime('Asia/Tokyo')"] {
            #expect((misfit(text, type) == nil) == fits, "\(text) in \(type)")
        }
    }

    @Test("Text no rule reads is left to the server", arguments: [
        ("twelve", "UInt8"), ("1.5", "Int32"), ("", "Decimal(4, 2)"), (".", "Decimal(4, 2)"), ("1700000000", "DateTime"),
        ("2024-01-01T10:00:00Z", "DateTime"), ("today", "Date"), ("abc", "FixedString(2)"), ("300", "String"),
        ("[300", "Array(UInt8)"), ("[300] x", "Array(UInt8)"), ("(300)", "Array(UInt8)"), ("[['a']]", "Array(UInt8)"),
        ("(300,1)", "Tuple(UInt8)"), ("{'a'}", "Map(String, UInt8)"), ("a0eebc99", "UUID"), ("300", "AggregateFunction(sum, UInt8)")
    ])
    func unreadTextPasses(text: String, type: String) {
        #expect(misfit(text, type) == nil)
    }

    @Test("Each element is read as the server reads it", arguments: [
        ("[ 1 , '300' ]", "Array(UInt8)", "300"),
        ("[[1],[],[2,300]]", "Array(Array(UInt8))", "300"),
        ("['a,300]','it\\'s','it''s',null]", "Array(String)", "NULL"),
        ("[(1,'x'),(2,NULL)]", "Array(Tuple(`a, b` UInt8, c Enum8('x' = 1, ')' = 2)))", "NULL"),
        ("{'a':1,'b:,}': 300}", "Map(String, UInt8)", "300"),
        ("{300:'a'}", "Map(UInt8, String)", "300"),
        ("[(0,1),(1e400,1)]", "Ring", "1e400"),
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
