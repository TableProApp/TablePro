import TableProSQLQuoting
import Testing

struct MySQLFloatColumnTests {
    @Test("The type name tells a FLOAT, and one the server cuts", arguments: [
        ("float", true, true), ("FLOAT", true, true), ("float unsigned zerofill", true, true),
        ("float(7,2)", true, false), ("float(7,2) unsigned", true, false),
        ("double", false, false), ("floating", false, false), ("", false, false)
    ] as [(String, Bool, Bool)])
    func typeNames(typeName: String, isFloat: Bool, isCut: Bool) {
        #expect(MySQLFloatColumn.isFloat(typeName: typeName) == isFloat)
        #expect(MySQLFloatColumn.isCut(typeName: typeName) == isCut)
    }

    @Test("The added column's name gives back the column's", arguments: ["f", "a`b", "\u{301}x", ""])
    func wideNames(column: String) {
        #expect(MySQLFloatColumn.column(ofWideName: MySQLFloatColumn.wideName(of: column)) == column)
        #expect(MySQLFloatColumn.column(ofWideName: column) == nil)
    }

    @Test("A shown FLOAT compares as the double the server holds", arguments: [
        ("3.1415927", "3.1415927410125732"), ("0.1", "0.10000000149011612"), ("1.5", "1.5"),
        ("000016777216", "16777216.0"), ("3.4028234e38", "3.4028234663852886e+38"), ("-3.4028234e38", "-3.4028234663852886e+38")
    ])
    func comparedValues(shown: String, compared: String) {
        #expect(MySQLFloatColumn.shownValue(shown, typeName: "float") == compared)
        #expect(MySQLFloatColumn.shownValue(shown, typeName: "float(20,10)") == compared)
        #expect(MySQLFloatColumn.typedValue(shown, typeName: "float") == compared)
    }

    @Test("A number no FLOAT is shown as is not rounded to one", arguments: ["16777217", "3.14159274", "1e-50", "3.40282349e38", "-3.4028235e38"])
    func otherNumbersStay(text: String) {
        #expect(MySQLFloatColumn.typedValue(text, typeName: "float") == nil)
    }

    @Test("A FLOAT(M,D) value is typed as its declared decimals show it")
    func scaledValues() {
        let compared = "3.1415927410125732"
        #expect(MySQLFloatColumn.typedValue("3.1415927410", typeName: "float(20,10)") == compared)
        #expect(MySQLFloatColumn.typedValue("000000003.1415927410", typeName: "float(20,10) unsigned zerofill") == compared)
        #expect(MySQLFloatColumn.typedValue("0.10", typeName: "float(7,2) unsigned") == "0.10000000149011612")
        #expect(MySQLFloatColumn.typedValue("3.1415927411", typeName: "float(20,10)") == nil)
        #expect(MySQLFloatColumn.typedValue("3.1415927410", typeName: "float") == nil)
    }

    @Test("Text that MySQL reads as no number stays text", arguments: ["abc", "", "inf", "nan", "0x10", "1e60"])
    func notANumber(text: String) {
        #expect(MySQLFloatColumn.typedValue(text, typeName: "float") == nil)
        #expect(MySQLFloatColumn.shownValue(text, typeName: "float(7,2)") == nil)
    }
}
