import TableProSQLQuoting
import Testing

struct MySQLJSONLiteralTests {
    @Test("Every JSON value is JSON, a bare word is not", arguments: [
        ("5", true), ("\"abc\"", true), ("null", true), ("true", true), ("{\"a\": [1, 2]}", true), (" [1] ", true),
        ("abc", false), ("", false), ("{'a': 1}", false), ("{\"a\": 1", false), ("NaN", false), ("5 6", false)
    ] as [(String, Bool)])
    func isJSON(value: String, expected: Bool) {
        #expect(MySQLJSONLiteral.isJSON(value) == expected)
    }

    @Test("A list splits between its values and not inside one", arguments: [
        ("1, 2,3", ["1", "2", "3"]),
        ("a, , b,", ["a", "b"]),
        ("{\"a\": 1, \"b\": [1, 2]}, [3, 4], \"x, y\"", ["{\"a\": 1, \"b\": [1, 2]}", "[3, 4]", "\"x, y\""]),
        ("\"a \\\" , b\", 5\" pipe, 6", ["\"a \\\" , b\"", "5\" pipe", "6"]),
        ("{\"a\": 1, 5", ["{\"a\": 1", "5"]),
        ("", [])
    ] as [(String, [String])])
    func listItems(list: String, expected: [String]) {
        #expect(MySQLJSONLiteral.listItems(list) == expected)
    }
}
