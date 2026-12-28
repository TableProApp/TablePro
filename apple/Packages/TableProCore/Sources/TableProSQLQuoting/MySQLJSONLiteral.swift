import Foundation

// MySQL compares a JSON column by value and a string literal as a JSON string, so `doc = '{"a": 1}'` finds nothing.
// Only a value that is JSON is cast: the server refuses the cast for anything else, and `doc = 'abc'` does find "abc".
nonisolated public enum MySQLJSONLiteral {
    public static func isJSON(_ value: String) -> Bool {
        (try? JSONSerialization.jsonObject(with: Data(value.utf8), options: .fragmentsAllowed)) != nil
    }

    public static func cast(_ quotedLiteral: String) -> String {
        "CAST(\(quotedLiteral) AS JSON)"
    }

    // A comma inside an object, an array or a string is part of the value. Items come trimmed, empty ones left out.
    public static func listItems(_ list: String) -> [String] {
        let scalars = list.unicodeScalars
        var items: [Substring.UnicodeScalarView] = []
        var start = scalars.startIndex
        var isOpen = false
        var startsItem = true
        var depth = 0
        var isInString = false
        var isEscaped = false
        for index in scalars.indices {
            let scalar = scalars[index]
            if isInString {
                if isEscaped {
                    isEscaped = false
                } else if scalar == "\\" {
                    isEscaped = true
                } else if scalar == "\"" {
                    isInString = false
                }
                continue
            }
            if startsItem, !scalar.properties.isWhitespace {
                startsItem = false
                isOpen = scalar == "{" || scalar == "[" || scalar == "\""
            }
            switch scalar {
            case "," where depth == 0:
                items.append(scalars[start ..< index])
                start = scalars.index(after: index)
                (isOpen, startsItem) = (false, true)
            case "\"" where isOpen:
                isInString = true
            case "{" where isOpen, "[" where isOpen:
                depth += 1
            case "}" where isOpen, "]" where isOpen:
                depth = max(0, depth - 1)
            default:
                break
            }
        }
        let rest = scalars[start...]
        // Nothing closed the last value, so its commas separate items after all.
        items += depth > 0 || isInString ? rest.split(separator: ",") : [rest]
        return items.map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
    }
}
