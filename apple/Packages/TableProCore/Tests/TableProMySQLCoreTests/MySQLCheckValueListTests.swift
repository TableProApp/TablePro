//
//  MySQLCheckValueListTests.swift
//  TableProTests
//
//  Column checks as MariaDB 13.0.2 printed them, beside spellings it did not print.
//

import Foundation
import Testing

@testable import TableProMySQLCore

struct MySQLCheckValueListTests {
    private func values(_ clause: String) -> [String]? {
        MySQLCheckValueList.parse(clause)?.values
    }

    @Test("A list of string literals gives its column and values")
    func plainList() {
        #expect(MySQLCheckValueList.parse("`c3` in ('a','b')")
            == MySQLCheckValueList.Values(column: "c3", values: ["a", "b"]))
        #expect(values("`c8` in ('ab','c')") == ["ab", "c"])
        #expect(values("`c16` in ('1','2')") == ["1", "2"])
    }

    @Test("A one-item IN, which the server prints as =, gives its one value")
    func equalsOneValue() {
        #expect(MySQLCheckValueList.parse("`c1` = 'a'") == MySQLCheckValueList.Values(column: "c1", values: ["a"]))
        #expect(values("`c` = ''") == [""])
    }

    @Test("Escapes decode as the server reads them, and \\% and \\_ keep their backslash")
    func escapedBodies() {
        let clause = #"`c4` in ('l1\nl2','t\tb','p\\%','u\\_','z\Z','n\0n','r\rr','q\'q','bs\\x','dq"x','bt`x')"#
        #expect(values(clause) == [
            "l1\nl2", "t\tb", #"p\%"#, #"u\_"#, "z\u{1A}", "n\u{0}n", "r\rr", "q'q", #"bs\x"#, "dq\"x", "bt`x",
        ])
        #expect(values(#"`status` in ('new','paid','it\'s','a\\b')"#) == ["new", "paid", "it's", #"a\b"#])
        #expect(values("`c` in ('it''s')") == ["it's"])
    }

    @Test("An empty string is a value")
    func emptyStringIsAValue() {
        #expect(values("`c10` in ('','x')") == ["", "x"])
    }

    @Test("Values keep the case and spelling written, and an exact duplicate is offered once")
    func exactValues() {
        #expect(values("`c12` in ('A','a')") == ["A", "a"])
        #expect(values("`x` in ('a','a','b')") == ["a", "b"])
        #expect(values("`c` in ('caf\u{E9}','cafe\u{301}')") == ["caf\u{E9}", "cafe\u{301}"])
    }

    @Test("Non-ASCII values read whole, a character outside the BMP included")
    func nonASCIIValues() {
        #expect(values("`c13` in ('café','日本','😀')") == ["café", "日本", "😀"])
        #expect(values("`c6` in ('xC3xA9','ü','n','b')") == ["xC3xA9", "ü", "n", "b"])
    }

    // `_ucs2'AB'` is U+4142 and `_latin1'é'` is the bytes of 'Ã©' read as UTF-8: an introduced literal is not its text.
    @Test("A literal under a charset introducer offers no picker", arguments: [
        "`lvl` in (_utf8mb4'x','y')", "`c` in (_ucs2'AB', 'x')", "`c` in (_latin1'é')", "`c` = _sjis'x'",
    ])
    func introducedLiteralsOfferNothing(clause: String) {
        #expect(MySQLCheckValueList.parse(clause) == nil)
    }

    // Measured on MariaDB 13.0.2: `c5 IN ('a', NULL)` accepts 'zzz'.
    @Test("A NULL item offers no picker, since the check then admits every value")
    func nullItemOffersNothing() {
        #expect(values("`c5` in ('a',NULL)") == nil)
        #expect(values("`c` in (null, 'a')") == nil)
    }

    @Test("A list of NULL alone offers nothing", arguments: ["`c` in (NULL)", "`c` = NULL", "`c` in (NULL,NULL)"])
    func onlyNullOffersNothing(clause: String) {
        #expect(MySQLCheckValueList.parse(clause) == nil)
    }

    @Test("A name in backticks or in ANSI double quotes, with its quote doubled inside")
    func quotedNames() {
        #expect(MySQLCheckValueList.parse("`a``b` in ('x','y')")?.column == "a`b")
        #expect(MySQLCheckValueList.parse(#""status" in ('new','paid')"#)
            == MySQLCheckValueList.Values(column: "status", values: ["new", "paid"]))
        #expect(MySQLCheckValueList.parse(#""a""b" = 'x'"#)?.column == #"a"b"#)
    }

    @Test("Outer parentheses at any depth, IN in any case and spaces around items are read")
    func looseSpelling() {
        #expect(values("((`c3` in ('a','b')))") == ["a", "b"])
        #expect(values(" ( `c` IN ( 'a' , 'b' ) ) ") == ["a", "b"])
        #expect(values("`c` In('a')") == ["a"])
    }

    @Test("Any other clause offers no values", arguments: [
        "`c2` not in ('a','b')",
        "`c7` in ('a' collate utf8mb4_bin,'b')",
        "`c11` in ('a','b') or `c11` is null",
        "`c15` in ('a','b') and `c15` <> 'b'",
        "ucase(`c14`) = 'A'",
        "`n` in (1,2)",
        "`c` in ('a',1)",
        "`c` in (0x41)",
        "`c` in (X'41')",
        "`c` in (N'a')",
        "`t`.`c` in ('a')",
        "c in ('a')",
        "`c` in ('a'",
        "`c` in ('a)",
        "`c` in ('a'))",
        "(`c` in ('a')",
        "`c` in ('a') x",
        "`c` in ('a' 'b')",
        "`c` in ()",
        "`c` inx ('a')",
        "`c` <=> 'a'",
        "`c` >= 'a'",
        "`c` = 'a' + 1",
        "'a' = `c`",
        "`c",
        "",
    ])
    func otherClausesOfferNothing(clause: String) {
        #expect(MySQLCheckValueList.parse(clause) == nil)
    }

    @Test("A column's own check gives values only when it names that column, matched without regard to case")
    func valuesOfTheColumnsOwnCheck() {
        #expect(MySQLCheckValueList.values(ofCheck: "`STATUS` in ('new','paid')", on: "status") == ["new", "paid"])
        #expect(MySQLCheckValueList.values(ofCheck: "`x` in ('a','b')", on: "y") == nil)
        #expect(MySQLCheckValueList.values(ofCheck: "`n` > 0", on: "n") == nil)
    }
}
