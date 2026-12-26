import Foundation
@testable import TableProPluginKit
import Testing

struct CSVTypeInferrerTests {
    @Test func testInfersInteger() {
        #expect(CSVTypeInferrer.infer(column: ["1", "-42", "0"]) == .integer)
    }

    @Test func testInfersRealWhenNotEveryValueIsWhole() {
        #expect(CSVTypeInferrer.infer(column: ["1", "2.5", "-0.25"]) == .real)
    }

    @Test(arguments: [
        ["02134", "10001", "90210"],
        ["-007", "5"],
        ["+84901234567", "+14155550100"],
        ["+1.5", "2.5"],
        ["00.5", "1.5"],
        ["12345678901234567890", "98765432109876543210"],
        ["9223372036854775808"],
        ["1.5", "9007199254740993"],
        ["1234567890123456.78"],
        ["3.14159265358979323846"],
        ["1.5", "1e999"],
        ["1e-400"],
        ["0x1F", "0x2A"]
    ])
    func testAColumnANumberTypeWouldChangeIsText(_ values: [String]) {
        #expect(CSVTypeInferrer.infer(column: values) == .text)
    }

    @Test(arguments: [
        ["0", "9223372036854775807", "-9223372036854775808"],
        ["1766700000000"]
    ])
    func testIntegersThatFit64BitsStayIntegers(_ values: [String]) {
        #expect(CSVTypeInferrer.infer(column: values) == .integer)
    }

    @Test(arguments: [
        ["10.50", "0.00", "-0.5", ".5", "5."],
        ["1.5", "9007199254740992"],
        ["56.829999999999998", "0.30000000000000004", "0.1"],
        ["1E+20", "1.2345678901234567E+19", "5e-324"],
        ["1.000000000000000056e-01", "2.000000000000000111e-01"],
        ["0.10000000000000000555", "-2.50000000000000000000"],
        ["1.5", "nan"]
    ])
    func testDecimalsADoubleGivesBackStayReal(_ values: [String]) {
        #expect(CSVTypeInferrer.infer(column: values) == .real)
    }

    @Test func testInfersBooleanFromEitherSpelling() {
        #expect(CSVTypeInferrer.infer(column: ["true", "FALSE", "Yes", "n", "T"]) == .boolean)
    }

    @Test func testInfersDateFromInternetDateTime() {
        #expect(CSVTypeInferrer.infer(column: ["2026-08-20T12:34:56Z"]) == .date)
        #expect(CSVTypeInferrer.infer(column: ["2026-08-20T12:34:56+02:00"]) == .date)
        #expect(CSVTypeInferrer.infer(column: ["2026-08-20T12:34:56-0700"]) == .date)
    }

    @Test(arguments: ["2026-08-20T12:34:56.123Z", "2024-02-29"])
    func testInfersDateFromFractionalSecondsAndLeapDay(_ value: String) {
        #expect(CSVTypeInferrer.infer(column: [value]) == .date)
    }

    @Test func testInfersDateFromCalendarDay() {
        #expect(CSVTypeInferrer.infer(column: ["2026-08-20", "1999-01-01", "0001-01-01"]) == .date)
    }

    @Test func testInfersDateFromTheLenientFormsTheFormatterAccepts() {
        #expect(CSVTypeInferrer.infer(column: ["  2026-08-20"]) == .date)
        #expect(CSVTypeInferrer.infer(column: ["2026/08/20"]) == .date)
        #expect(CSVTypeInferrer.infer(column: ["-0001-01-01"]) == .date)
        #expect(CSVTypeInferrer.infer(column: ["2023-02-29"]) == .date)
    }

    @Test func testRejectsImpossibleCalendarDay() {
        #expect(CSVTypeInferrer.infer(column: ["2026-13-45"]) == .text)
    }

    @Test func testRejectsBasicFormatDate() {
        #expect(CSVTypeInferrer.infer(column: ["20260820"]) == .integer)
    }

    @Test func testFallsBackToTextForMixedValues() {
        #expect(CSVTypeInferrer.infer(column: ["2026-08-20", "not a date"]) == .text)
        #expect(CSVTypeInferrer.infer(column: ["hello"]) == .text)
    }

    @Test func testEmptyValuesAreSkippedAndAnEmptyColumnIsText() {
        #expect(CSVTypeInferrer.infer(column: ["", "7", ""]) == .integer)
        #expect(CSVTypeInferrer.infer(column: ["", ""]) == .text)
        #expect(CSVTypeInferrer.infer(column: []) == .text)
    }

    @Test func testInferColumnsHandlesRaggedRows() {
        let rows = [
            ["1", "true", "2026-08-20"],
            ["2", "no"],
            ["3", "yes", "1999-01-01", "extra"]
        ]
        #expect(CSVTypeInferrer.inferColumns(rows: rows, columnCount: 3) == [.integer, .boolean, .date])
    }

    @Test func testOnlyTheFirstSampleSizeValuesAreRead() {
        let values = Array(repeating: "1", count: CSVTypeInferrer.sampleSize) + ["not a number"]
        #expect(CSVTypeInferrer.infer(column: values) == .integer)
    }
}
