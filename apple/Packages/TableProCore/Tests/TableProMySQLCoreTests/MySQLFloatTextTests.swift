import Testing

@testable import TableProMySQLCore

struct MySQLFloatTextTests {
    @Test("A FLOAT reads as the shortest text that names it, laid out as the server prints one", arguments: [
        (0, "0"),
        (-0.0, "-0"),
        (0.1, "0.1"),
        (1.5, "1.5"),
        (100, "100"),
        (1_234_567, "1234567"),
        (16_777_216, "16777216"),
        (3.1415927, "3.1415927"),
        (0.000012345678, "0.000012345678"),
        (1e-10, "0.0000000001"),
        (1e14, "100000000000000"),
        (1e15, "1e15"),
        (1.2345679e17, "1.2345679e17"),
        (-3.4e38, "-3.4e38"),
        (Float.greatestFiniteMagnitude, "3.4028234e38"),
        (-Float.greatestFiniteMagnitude, "-3.4028234e38"),
        (Float.leastNormalMagnitude, "1.1754944e-38"),
        (Float.leastNonzeroMagnitude, "1e-45")
    ] as [(Float, String)])
    func shortestText(value: Float, text: String) {
        #expect(MySQLFloatText.text(of: value) == text)
    }

    @Test("Every text reads back as the same FLOAT")
    func readsBack() {
        for step in 0 ..< 50_000 {
            let value = Float(bitPattern: UInt32(truncatingIfNeeded: step &* 85_899 &+ 1))
            guard value.isFinite else { continue }
            #expect(Float(MySQLFloatText.text(of: value))?.bitPattern == value.bitPattern)
        }
    }

    @Test("The largest FLOAT reads as a number the server takes back")
    func largestFloatStaysInRange() throws {
        let text = MySQLFloatText.text(of: .greatestFiniteMagnitude)
        #expect(Float(text) == .greatestFiniteMagnitude)
        #expect(try #require(Double(text)) <= Double(Float.greatestFiniteMagnitude))
    }

    @Test("A ZEROFILL column keeps its width")
    func zerofill() {
        #expect(MySQLFloatText.text(of: 16_777_216, zerofillWidth: 12) == "000016777216")
        #expect(MySQLFloatText.text(of: 1.5, zerofillWidth: 12) == "0000000001.5")
        #expect(MySQLFloatText.text(of: 1e20, zerofillWidth: 12) == "000000001e20")
        #expect(MySQLFloatText.text(of: 123_456.79, zerofillWidth: 4) == "123456.79")
    }
}
