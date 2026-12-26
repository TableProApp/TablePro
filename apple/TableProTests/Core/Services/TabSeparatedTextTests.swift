//
//  TabSeparatedTextTests.swift
//  TableProTests
//

@testable import TablePro
import Testing

struct TabSeparatedTextTests {
    @Test("A quoted cell keeps its line breaks, tabs and quotes")
    func quotedCells() {
        #expect(TabSeparatedText.lines(in: "1\tAnn\t\"12 High St\nLeeds\"\r\n2\tBob\t\"say \"\"hi\"\"\"") == [
            ["1", "Ann", "12 High St\nLeeds"],
            ["2", "Bob", "say \"hi\""],
        ])
        #expect(TabSeparatedText.lines(in: "\"a\tb\"\tc") == [["a\tb", "c"]])
        #expect(TabSeparatedText.lines(in: "\"one\r\ntwo\"\t\"\n\"\r\n") == [["one\r\ntwo", "\n"], [""]])
        #expect(TabSeparatedText.lines(in: "\"\"\"quoted\"\"\"\tx") == [["\"quoted\"", "x"]])
    }

    @Test("Quotes a spreadsheet would not have added are part of the value", arguments: [
        "\"hello\"", "\"\"", "\"", "5\" pipe", "say \"\"hi\"\"", "\"key\": \"value\",", "\"a\" b", " \"a\"", "\"a\"\"",
    ])
    func literalQuotes(cell: String) {
        #expect(TabSeparatedText.lines(in: cell) == [[cell]])
        #expect(TabSeparatedText.lines(in: "1\t\(cell)\n2\tb") == [["1", cell], ["2", "b"]])
    }

    @Test("A quote that is never closed leaves every line and cell after it as it is")
    func unclosedQuote() {
        #expect(TabSeparatedText.lines(in: "\"one\tb\nc\td") == [["\"one", "b"], ["c", "d"]])
        #expect(TabSeparatedText.lines(in: "\"one\nx\t\"two\nthree\"") == [["\"one"], ["x", "two\nthree"]])
    }

    @Test("Every kind of line break ends a line once, and empty lines stay")
    func lineBreaks() {
        #expect(TabSeparatedText.lines(in: "a\nb\rc\r\nd\u{2028}e\u{85}f") == [["a"], ["b"], ["c"], ["d"], ["e"], ["f"]])
        #expect(TabSeparatedText.lines(in: "a\t\n\n\tb\n") == [["a", ""], [""], ["", "b"], [""]])
        #expect(TabSeparatedText.lines(in: "") == [[""]])
    }

    @Test("A combining mark behind a quote does not hide it")
    func combiningMarks() {
        #expect(TabSeparatedText.lines(in: "\"\u{301}a\nb\"\tc") == [["\u{301}a\nb", "c"]])
    }
}
