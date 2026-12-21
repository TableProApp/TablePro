import Foundation

// How GET_DDL is told which routine it describes. It folds a bare name to upper case and reads a dot in one as a
// separator, so each name the catalog returned is quoted.
public enum SnowflakeRoutineReference {
    public static func text(schema: String?, name: String, argumentTypes: String) -> String {
        [schema, name]
            .compactMap { $0?.isEmpty == false ? $0 : nil }
            .map { "\"\($0.replacingOccurrences(of: "\"", with: "\"\"", options: .literal))\"" }
            .joined(separator: ".") + argumentTypes
    }
}
