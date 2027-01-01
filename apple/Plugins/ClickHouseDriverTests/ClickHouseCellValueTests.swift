//
//  ClickHouseCellValueTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

struct ClickHouseCellValueTests {
    private func misfit(_ text: String, _ declared: String, server: String = "26.8.81.5") -> String? {
        do throws(ClickHouseCellValue.Misfit) {
            _ = try ClickHouseTypedValue(.text(text), for: ClickHouseCellType(declared, server: ClickHouseServerVersion(server)))
            return nil
        } catch {
            return error.value
        }
    }

    private func sent(_ text: String, _ declared: String, server: String) -> ClickHouseTypedValue? {
        try? ClickHouseTypedValue(.text(text), for: ClickHouseCellType(declared, server: ClickHouseServerVersion(server)))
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
        ("Decimal(4, 2)", ["99.99", "-0.10", "1.500", "0012.5", "1e1", "150e-1", "0.000"], ["100", "1.239", "1e2", "15e-3", ".", "-", "+", "-.", "e5"]),
        ("Decimal(3)", ["999", "1.0"], ["1000", "0.5"]),
        ("Float64", ["1e308", "inf", "-nan", ".5", "1."], ["1e400", "-1e400", ".", "-."]),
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

    // 26.3 stored 20240105 as 1970-08-23 and `1970-01-01 03:00:00+5` not at all. 26.8 stored both as written, and 5 as
    // January 5 of last year.
    @Test("A time is sent in the one form every release reads the same way", arguments: [
        ("DateTime('UTC')", "2024-01-05", "2024-01-05 00:00:00"),
        ("DateTime('UTC')", "2024/1/5 9:05", "2024-01-05 09:05:00"),
        ("DateTime('UTC')", "2024.01.05T10:00:00.0", "2024-01-05 10:00:00"),
        ("DateTime('UTC')", "20240105", "2024-01-05 00:00:00"),
        ("DateTime('UTC')", "20240105101010", "2024-01-05 10:10:10"),
        ("DateTime('UTC')", "20240105T101010", "2024-01-05 10:10:10"),
        ("DateTime('UTC')", "2024 01 05 10:00:00", "2024-01-05 10:00:00"),
        ("DateTime('UTC')", "0", "0000000000"),
        ("DateTime64(3, 'UTC')", "0", "0000000000.0"),
        ("DateTime('UTC')", "1700000000", "1700000000"),
        ("DateTime('UTC')", "123456789", "0123456789"),
        ("DateTime('UTC')", "1700000000000", "1700000000"),
        ("DateTime('UTC')", "1970-01-01 03:00:00+5", nil),
        ("DateTime('UTC')", "2106-02-07 09:28:15+5", "4294960095"),
        ("DateTime", "2024-01-05T10:00:00-0530", "1704468600"),
        ("DateTime", "1970-01-01 00:00:00 UTC", "0000000000"),
        ("DateTime64(3, 'UTC')", "2024-01-05 10:00:00.1230", "2024-01-05 10:00:00.123"),
        ("DateTime64(3, 'UTC')", "1700000000123", "1700000000.123"),
        ("DateTime64(3, 'UTC')", "1700000000123000", "1700000000.123"),
        ("DateTime64(3, 'UTC')", "5000000000.5", "5000000000.5"),
        ("DateTime64(3, 'UTC')", "2024-01-05T10:00:00.5Z", "1704448800.5"),
        ("DateTime64(6, 'UTC')", "1700000000123", "1700000000.123"),
        ("DateTime64(0, 'UTC')", "1700000000.0", "1700000000"),
        ("DateTime64(3, 'America/New_York')", "2299/12/31 23:59:59", "2299-12-31 23:59:59.0"),
        ("Nullable(DateTime64(3))", "2299-12-31T23:59:59", "2299-12-31 23:59:59.0"),
        ("DateTime64(0)", "2299-12-31 23:59:59", "2299-12-31 23:59:59"),
        ("Date", "2024-1-5", "2024-01-05"),
        ("Date", "2024-01-05T00:00:00Z", "2024-01-05"),
        ("Date32", "20240105", "2024-01-05"),
        ("String", "20240105", "20240105")
    ] as [(String, String, String?)])
    func canonicalTimes(type: String, text: String, expected: String?) {
        for server in ["26.3.1", "26.8.1"] {
            let sent = sent(text, type, server: server)
            #expect(sent?.parameter == expected.map { .text($0) }, "\(text) in \(type) on \(server)")
            #expect(sent.map { $0.sql.contains("BestEffort") } != true, "\(text) in \(type) on \(server)")
        }
    }

    @Test("A time no server holds as written is refused whatever its release", arguments: [
        ("DateTime('UTC')", [
            "", "5", "12.5", "12345", "000001", "196001", "1960.01", "1960", "5000000000", "5000000000000", "1700000000.5",
            "1700000000123", "12345678901", "19600105", "19600105101010", "20240105 250000", "300000-01-01 00:00:00",
            "05/01/1960 10:00:00", "05/01/2200", "05 Jan 1970", "05 Jan 2106", "05 Jan 2024 25:00:00",
            "05 Jan 2024 250000", "05 Jan 2024 10:00:00.5", "2024-01-05 10:00:00+99:00",
            "1/5/2024", "01/05/2024 10:00:00", "01-05-2024", "01.05.2024", "0/5/2024", "0/13/2024", "0/0/2024", "0 Jan 2024",
            "2024-01-00 10:00 PM", "1/5/24", "1/13-2024",
            "2024", "2024-01", "2024.5", "12,2024", "1 2 2024", "05 Jan 2024 25", "05 Jan 2024 10",
            "05 Jan 2024 10:00:00 +9900", "05 Jan 2024 10:00:00 +24", "05 Jan 2024 10:00 EST", "5 Foo 2024", "00",
            "2024/1-5 10:00 PM", "2024 1-5 10:00 PM", "5-marraskuu-2024", "5 Janu 2024", "05 Jan 2024 13:00 AM",
            "2024-01-05 00:30 PM", "Fri Jan  0 10:00:00 2024", "Fri Jan  5 25:00:00 2024", "Fri Jan  5 10:00:00 1960"
        ]),
        ("DateTime64(3, 'UTC')", [
            "", "5", "-5", "12.5", "000001", "5000000000.1234", "1700000000123456", "20240105.5", "00000101", "300000-01-01",
            "05 Jan 2024 10:00:00.1234", "0001-01-01 00:00:00+05:00", "9999-12-31 23:59:59-05:00"
        ]),
        ("Date", ["5", "1700000000", "2024-01-05 10:00 AM", "05 Jan 2024", "2024-01-05 00:00:00+05:00"])
    ])
    func refusedTimes(type: String, refused: [String]) {
        for server in ["26.3.1", "26.8.1"] {
            for text in refused {
                #expect(misfit(text, type, server: server) == text, "\(text) in \(type) on \(server)")
            }
        }
    }

    // 26.3 casts `5 Jan 2024 10:00:00` to 1970 and `2024-01-05 10:00 PM` to 10:01:33. Its function reads both.
    @Test("A time in words goes to the server's best-effort reader by name", arguments: [
        ("DateTime", "5 Jan 2024 10:00:00", "parseDateTimeBestEffort(?)"),
        ("Nullable(DateTime('UTC'))", "2024-01-05 10:00 PM", "parseDateTimeBestEffort(?, 'UTC')"),
        ("DateTime64(3)", "13/01/2024 10:00:00.123", "parseDateTime64BestEffort(?, 3)"),
        ("DateTime", "1/13/2024 9:05:00 AM", "parseDateTimeBestEffort(?)"),
        ("DateTime", "5/5/2024", "parseDateTimeBestEffort(?)"),
        ("DateTime", "5-January-2024 10:00", "parseDateTimeBestEffort(?)"),
        ("DateTime", "Fri, 05 Jan 2024 10:00:00 -0500", "parseDateTimeBestEffort(?)"),
        ("DateTime", "jan 5, 2024 10:00:00 GMT", "parseDateTimeBestEffort(?)"),
        ("DateTime", "Fri Jan  5 00:00:00 2024", "parseDateTimeBestEffort(?)"),
        ("DateTime", "2024-01-05 12:30 AM", "parseDateTimeBestEffort(?)"),
        ("DateTime64(6, 'Asia/Tokyo')", "1960-01-05T10:00:00Z", "parseDateTime64BestEffort(?, 6, 'Asia/Tokyo')"),
        ("DateTime", "2024-01-05 10:00:00+530", "parseDateTimeBestEffort(?)")
    ])
    func wordedTimes(type: String, text: String, sql: String) {
        for server in ["26.3.1", "26.8.1"] {
            let sent = sent(text, type, server: server)
            #expect(sent?.sql == sql)
            #expect(sent?.parameter == .text(text))
        }
    }

    @Test("A time in a list is written again and the text beside it is not", arguments: [
        (
            "['2299-12-31 23:59:59', 1700000000123,NULL ]",
            "Array(Nullable(DateTime64(3)))", "['2299-12-31 23:59:59.0', '1700000000.123',NULL ]"
        ),
        (
            "('2299-12-31 23:59:59','2299-12-31 23:59:59','it\\'s')",
            "Tuple(at DateTime64(3), b String, c String)", "('2299-12-31 23:59:59.0','2299-12-31 23:59:59','it\\'s')"
        ),
        ("('20240105' ,)", "Tuple(DateTime)", "('2024-01-05 00:00:00' ,)"),
        ("[20240105,0]", "Array(DateTime)", "['2024-01-05 00:00:00','0000000000']"),
        ("{'20240105':'20240105'}", "Map(String, Date)", "[{'20240105':'2024-01-05'}]")
    ])
    func timesInLists(text: String, type: String, expected: String) {
        #expect(sent(text, type, server: "26.3.1")?.parameter == .text(expected))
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
        ("twelve", "UInt8"), ("1.5", "Int32"), ("", "Decimal(4, 2)"),
        ("abc", "FixedString(2)"), ("300", "String"),
        ("a0eebc99", "UUID"), ("300", "AggregateFunction(sum, UInt8)")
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
        ("(300, )", "Tuple(UInt8)", "300"),
        ("['2024-02-30']", "SimpleAggregateFunction(groupArrayArray, Array(Date))", "2024-02-30")
    ])
    func elements(text: String, type: String, refused: String) {
        #expect(misfit(text, type) == refused)
    }

    // The server stores `[ , ]` as [0] and `{'a':1}, {'b':2}`, sent to it in an array, as {'a':1}.
    @Test("Text that is not one whole list is refused", arguments: [
        ("Array(UInt8)", ["", "NULL", "[300", "[300] x", "(300)", "[['a']]", "[ , ]", "[1,,]", "[1,", "[1],[2]"]),
        ("Tuple(UInt8)", ["(300,1)", "(1,,)"]),
        ("Tuple(UInt8, String)", ["(1,'a',)"]),
        ("Map(String, UInt8)", ["", " ", "NULL", "{'a'}", "{'a':}", "{'a':1,'b'}", "{'a':1}, {'b':2}", "{'a':1}]", "{,}", "{'a':1,,}"])
    ])
    func unreadListsAreRefused(type: String, refused: [String]) {
        for text in refused {
            #expect(misfit(text, type) != nil, "\(text) in \(type)")
        }
    }

    @Test("The comma the server takes before the end of a list hides no value", arguments: [
        ("[300,]", "Array(UInt8)"), ("[[1,],[300 , ],]", "Array(Array(UInt8))"), ("{'a':300,}", "Map(String, UInt8)"),
        ("(300,)", "Tuple(UInt8)"), ("[(300,'x')]", "Nested(a UInt8, b String)")
    ])
    func closingComma(text: String, type: String) {
        #expect(misfit(text, type) == "300")
        #expect(misfit(text.replacing("300", with: "3"), type) == nil)
    }

    // A Variant prints an array bare, a Dynamic a map, and a JSON its text in quotes.
    @Test("A value of an open type is taken as the server prints it", arguments: [
        ("{'a':[1,2],'b':'x,y}','c':NULL,'d':7}", "Map(String, Variant(Array(UInt8), String, UInt8))"),
        ("{'a':'1','c':NULL,'d':{'k':'v]','l':\"}\"},'f':'(1,\\'b\\')'}", "Map(String, Dynamic)"),
        ("{'a':'{\"x\":1,\"y\":[1,{\"z\":\"b}c,d\"}]}','b':'{}'}", "Map(String, JSON)"),
        ("['a',1,NULL,[1,2]]", "Array(Variant(Array(UInt8), String, UInt8))"),
        ("(NULL,'{}')", "Tuple(Dynamic, JSON(a UInt8))")
    ])
    func openTypes(text: String, type: String) {
        #expect(sent(text, type, server: "26.3.1")?.parameter == .text(type.hasPrefix("Map") ? "[\(text)]" : text))
    }

    // The server takes text for a date where it can: 2024-02-30 is March 1, and on 26.8 `may` and `5` are days too.
    @Test("Text in a Variant with a date is stored as text unless it is a real day", arguments: ["26.3.1", "26.8.1"])
    func variantTimes(server: String) {
        let date = "Variant(Date, LowCardinality(String), UInt8)"
        let time = "Variant(DateTime('UTC'), String)"
        for (type, texts) in [
            (date, ["2024-02-30", "20240105", "2024/01/05", "1960-01-01", "2024-01-05 x", "5 items", "7", ""]),
            (time, ["2024-02-30", "1/5/2024", "5", "may", "2024", "1700000000", "2024-01-05 25:00:00", "2024-01-05 10:00:00.5", "2024 budget"]),
            ("Variant(DateTime64(3), String)", ["", "2024-01-05T10:00:00Z"])
        ] {
            let plain = type == date ? "Variant(LowCardinality(String), UInt8)" : "Variant(String)"
            for text in texts {
                let sent = sent(text, type, server: server)
                #expect(sent?.sql == "CAST(?, '\(plain)')", "\(text) in \(type)")
                #expect(sent?.parameter == .text(text))
            }
        }
        for (type, text, form) in [
            (date, "2024-01-05", "2024-01-05"), (time, "2024-01-05", "2024-01-05 00:00:00"),
            ("Variant(DateTime64(3), String)", "1960-01-01 10:00:00.500", "1960-01-01 10:00:00.5")
        ] {
            #expect(sent(text, type, server: server)?.sql == "?")
            #expect(sent(text, type, server: server)?.parameter == .text(form))
        }
        #expect(misfit("2024-02-30", "Variant(Date)", server: server) == "2024-02-30")
    }

    @Test("A Variant in a list is read without its dates where no element is one", arguments: [
        ("['2024-02-30',7,NULL]", "Array(Variant(Date, String, UInt8))", "CAST(?, 'Array(Variant(String, UInt8))')"),
        ("['may','5']", "Array(Variant(DateTime, String))", "CAST(?, 'Array(Variant(String))')"),
        ("{'a':'1/5/2024'}", "Map(String, Variant(DateTime, String))", "CAST(?, 'Array(Map(String, Variant(String)))')[1]"),
        ("(1,'2024-02-30')", "Tuple(a Nullable(UInt8), b Variant(Date, String))", "CAST(?, 'Tuple(Nullable(UInt8), Variant(String))')"),
        ("['2024-01-05','5 items','marble','2024 budget']", "Array(Variant(Date, String))", "?"),
        ("['2024-01-05 10:00:00','5 items','marble','sun']", "Array(Variant(DateTime, String))", "?"),
        ("[]", "Array(Variant(Date, String))", "?"),
        ("['a',7]", "Array(Variant(String, UInt8))", "?"),
        ("[['2024-01-05'],'x']", "Array(Variant(Array(Date), String))", "?"),
        ("[[20240105],'x']", "Array(Variant(Array(Date), Array(UInt32), String))", "CAST(?, 'Array(Variant(Array(UInt32), String))')"),
        ("[[1],'x']", "Array(Variant(Array(Date), Array(UInt8), String))", "CAST(?, 'Array(Variant(Array(UInt8), String))')")
    ])
    func variantsInLists(text: String, type: String, sql: String) {
        let sent = sent(text, type, server: "26.8.1")
        #expect(sent?.sql == sql)
        #expect(sent?.parameter == .text(type.hasPrefix("Map") ? "[\(text)]" : text))
    }

    @Test("Text that may be read as a date is refused beside a real one", arguments: [
        ("['2024-01-05','2024-02-30']", "Array(Variant(Date, String))", "2024-02-30"),
        ("['2024-01-05 10:00:00','5']", "Array(Variant(DateTime, String))", "5"),
        ("{'a':'2024-01-05 10:00:00','b':'may'}", "Map(String, Variant(DateTime, String))", "may"),
        ("['2024-02-30',7]", "Array(Dynamic)", "2024-02-30"),
        ("{'a':'1/5/2024','b':7}", "Map(String, Dynamic)", "1/5/2024"),
        ("{'a':{'k':'2024-02-30'}}", "Map(String, Dynamic)", "2024-02-30"),
        ("[['5 Jan 2024']]", "Array(Dynamic)", "5 Jan 2024")
    ])
    func unsureBesideTimes(text: String, type: String, refused: String) {
        #expect(misfit(text, type) == refused)
    }

    private static let separators = (32...126).map { String(UnicodeScalar(UInt8($0))) }.filter { !"0123456789".contains($0) }

    private func inQuotes(_ text: String) -> String {
        "'" + text.replacing("\\", with: "\\\\").replacing("'", with: "\\'") + "'"
    }

    // What 26.3 and 26.8 store as a day, measured with each printable character between its parts.
    @Test("No character between the parts of a day lets it pass for text in a Dynamic")
    func separatorsInDynamic() {
        var missed: [String] = []
        for first in Self.separators {
            for second in Self.separators {
                let isYearFirst = "-/:".contains(first) && "-/:".contains(second)
                let isDayFirst = "-/".contains(first) && " -/Z".contains(second)
                for (text, isDay) in [
                    ("2024\(first)02\(second)30", isYearFirst), ("5\(first)1\(second)2024", isDayFirst), ("1\(first)5\(second)24", isDayFirst)
                ] where isDay && misfit("[\(inQuotes(text)),7]", "Array(Dynamic)") != text {
                    missed.append(text)
                }
            }
        }
        #expect(missed.isEmpty)
        for text in ["2024:01:05 10:00:00", "2024-02-30 10:00:00", "5 Jan 2024", "5-Jan-2024", "5/Jan/2024", "Jan 5 2024", "2024-02-30T10:00:00Z"] {
            #expect(misfit("['\(text)',7]", "Array(Dynamic)") == text)
        }
        for text in [
            "10:30", "12:34:56", "192.168.1.1", "555 1234 5678", "555-123-4567", "2024-01 plan", "2024_02_30", "2024.02.30", "2024-01", "5 items", "may 5",
            "1234 5678 9012 3456", "00:1A:2B:3C"
        ] {
            #expect(misfit("['\(text)',7]", "Array(Dynamic)") == nil, "\(text)")
        }
    }

    // In a Variant the server takes any one character there, and for a DateTime 26.8 takes `2024_01` too.
    @Test("No character between the parts of a day lets it pass for text beside a day in a Variant")
    func separatorsInVariant() {
        let date = "Array(Variant(Date, String))"
        let time = "Array(Variant(DateTime, String))"
        var missed: [String] = []
        for first in Self.separators {
            let days = ["2024\(first)1\(first)5"] + Self.separators.map { "2024\(first)02\($0)30" }
            missed += days.filter { misfit("['2024-01-05',\(inQuotes($0))]", date) != $0 }
            let times = days + ["2024\(first)01", "2024\(first)02\(first)30 10:00:00", "2024-02-30 10\(first)00\(first)01"]
            missed += times.filter { misfit("['2024-01-05 10:00:00',\(inQuotes($0))]", time) != $0 }
        }
        #expect(missed.isEmpty)
        for text in ["2024-01 plan", "2024_01_05 backup", "2024-W05", "v2024_01_05", "5 items", "2024 budget", "2024-02-30 x"] {
            #expect(misfit("['2024-01-05','\(text)']", date) == nil, "\(text)")
            #expect(misfit("['2024-01-05 10:00:00','\(text)']", time) == nil, "\(text)")
        }
    }

    @Test("An escape in a list hides no value", arguments: [
        ("['2024-01-05','2024\\/02\\/30']", "Array(Variant(Date, String))", "2024/02/30"),
        ("['\\x32024-02-30',7]", "Array(Dynamic)", "2024-02-30"),
        ("[['2024\\-02-30']]", "Array(Dynamic)", "2024-02-30")
    ])
    func escapes(text: String, type: String, refused: String) {
        #expect(misfit(text, type) == refused)
    }

    @Test("A Dynamic in a list is read as text where the server would change a date", arguments: [
        ("['2024-02-30',NULL]", "Array(Dynamic)", "CAST(?, 'Array(Nullable(String))')"),
        ("{'a':'1/5/2024'}", "Map(String, Dynamic)", "CAST(?, 'Array(Map(String, Nullable(String)))')[1]"),
        ("('1960-01-01',1)", "Tuple(Dynamic(max_types=4), UInt8)", "CAST(?, 'Tuple(Nullable(String), UInt8)')"),
        ("['2024-01-05 25:00:00']", "Array(Dynamic)", "CAST(?, 'Array(Nullable(String))')"),
        ("['2024-01-05 10:00:00.5']", "Array(Dynamic)", "CAST(?, 'Array(Nullable(String))')"),
        ("['2024-01-05','2024-01-05 10:00:00','2024-01-05 10:00:00.500000000',7]", "Array(Dynamic)", "?"),
        ("['12','10:30','may','5 items','2024-01 plan','192.168.1.1','555 1234 5678',7]", "Array(Dynamic)", "?"),
        ("{'a':'2024-01-05','b':7}", "Map(String, Dynamic)", "CAST(?, 'Array(Map(String, Dynamic))')[1]")
    ])
    func dynamicTimes(text: String, type: String, sql: String) {
        #expect(sent(text, type, server: "26.8.1")?.sql == sql)
    }

    // An INSERT of a map keeps no types there: a day is stored as 19727, and 7 beside a Date as 1970-01-08.
    @Test("Before 26.8 a day in a Map of Dynamic is text, and no other value is beside it")
    func olderMaps() {
        let text = sent("{'a':'2024-01-05'}", "Map(String, Dynamic)", server: "26.3.1")
        #expect(text?.sql == "CAST(?, 'Array(Map(String, Nullable(String)))')[1]")
        for (text, type, refused) in [
            ("{'a':'2024-01-05','b':7}", "Map(String, Dynamic)", "2024-01-05"),
            ("{'a':['2024-01-05']}", "Map(String, Dynamic)", "2024-01-05"),
            ("{'a':7}", "Map(String, Variant(Date, UInt8))", "7"),
            ("{'a':'x','b':7}", "Map(String, Variant(DateTime, String, UInt8))", "7")
        ] {
            #expect(misfit(text, type, server: "26.3.1") == refused, "\(text)")
            #expect(misfit(text, type, server: "26.8.1") == nil, "\(text)")
        }
        #expect(misfit("{'a':7}", "Map(String, Variant(DateTime64(3), UInt8))", server: "26.3.1") == nil)
    }

    // INSERT data for a Dynamic is read as text, so a bare `{p1:String}` is what was stored.
    @Test("A value for a Dynamic column is sent in a cast", arguments: ["Dynamic", "Dynamic(max_types=4)"])
    func dynamicIsCast(type: String) {
        let sent = sent("300", type, server: "26.3.1")
        #expect(sent?.sql == "CAST(? AS String)")
        #expect(sent?.parameter == "300")
    }

    // An INSERT stores NULL as {}. A new row's untouched cells are NULL too, so only an import can tell.
    @Test("An imported NULL is refused by a Map")
    func importedNull() {
        #expect(throws: ClickHouseError.self) {
            _ = try ClickHouseTypedValue.values([.null], typeNames: ["Map(String, UInt8)"], server: nil)
        }
    }

    @Test("NULL fits where the element is Nullable, and nesting past the type is refused")
    func nullAndDepth() {
        #expect(misfit("[NULL]", "Array(LowCardinality(Nullable(String)))") == nil)
        #expect(misfit(String(repeating: "[", count: 200_000), "Array(Array(UInt8))") != nil)
    }
}
