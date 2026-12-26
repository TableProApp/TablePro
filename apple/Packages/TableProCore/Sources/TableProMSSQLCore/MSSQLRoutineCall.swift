import Foundation
import TableProSQLQuoting

/// The batch that calls one stored routine with values from a form.
///
/// Output parameters and the return code live in local variables, which end with their batch, so the declarations, the
/// call and the read of the results stay together. They carry no semicolon between them: the app splits a script at
/// each one, and a piece of this text means nothing alone.
public struct MSSQLRoutineCall: Sendable, Equatable {
    public enum Form: Sendable, Equatable {
        case procedure
        case scalarFunction
        case tableFunction

        // sys.objects.type is char(2), so a code can arrive padded. Nil for an aggregate, which no form can call.
        public init?(objectType: String) {
            switch objectType.trimmingCharacters(in: .whitespaces).uppercased() {
            case "P", "PC", "X": self = .procedure
            case "FN", "FS": self = .scalarFunction
            case "IF", "TF", "FT": self = .tableFunction
            default: return nil
            }
        }
    }

    public struct Parameter: Sendable, Equatable {
        public let name: String
        public let isOutput: Bool
        // As a DECLARE spells it: `nvarchar(50)` or `[dbo].[Email]`.
        public let typeName: String
        // The system type under an alias, which decides how a text value becomes one.
        public let baseTypeName: String
        // A table or a cursor, which no typed value can be.
        public let isTabular: Bool

        public init(name: String, isOutput: Bool, typeName: String, baseTypeName: String, isTabular: Bool = false) {
            self.name = name
            self.isOutput = isOutput
            self.typeName = typeName
            self.baseTypeName = baseTypeName.lowercased()
            self.isTabular = isTabular
        }

        // A local variable can't be one of the three old large types, and the server converts these to them.
        var variableType: String {
            switch baseTypeName {
            case "text": return "varchar(max)"
            case "ntext": return "nvarchar(max)"
            case "image": return "varbinary(max)"
            case "timestamp", "rowversion": return "binary(8)"
            default: return typeName
            }
        }

        // A value arrives as nvarchar, which the server turns into every type but these on its own (Msg 206, Msg 257).
        func converted(_ marker: String) -> String? {
            switch baseTypeName {
            case "binary", "varbinary", "image", "timestamp", "rowversion":
                return "CONVERT(\(variableType), \(marker), 1)"
            case "sql_variant":
                return "CONVERT(nvarchar(4000), \(marker))"
            default:
                return nil
            }
        }
    }

    private static let returnCodeName = "@return_code"
    private static let returnCodeColumn = "Return Code"

    public let schema: String
    public let name: String
    public let form: Form
    public let parameters: [Parameter]

    public init(schema: String, name: String, form: Form, parameters: [Parameter]) {
        self.schema = schema
        self.name = name
        self.form = form
        self.parameters = parameters
    }

    /// `markers` runs parallel to `parameters`. An input without one is left to the default the routine declares.
    public func statement(markers: [String?]) -> String {
        let placeholders = parameters.indices.map { index in
            (markers.indices.contains(index) ? markers[index] : nil).map { ":\($0)" }
        }
        let routine = MSSQLSchemaQueries.bracketed(schema: schema, table: name)
        switch form {
        case .procedure:
            return procedureBatch(calling: routine, placeholders: placeholders)
        case .scalarFunction:
            return "SELECT \(routine)(\(functionArguments(placeholders))) AS \(Self.columnName(name))"
        case .tableFunction:
            return "SELECT * FROM \(routine)(\(functionArguments(placeholders)))"
        }
    }

    private func functionArguments(_ placeholders: [String?]) -> String {
        zip(parameters, placeholders).map { parameter, placeholder in
            guard let placeholder else { return "DEFAULT" }
            return parameter.converted(placeholder) ?? placeholder
        }
        .joined(separator: ", ")
    }

    private func procedureBatch(calling routine: String, placeholders: [String?]) -> String {
        let returnCode = returnCodeVariable
        var declarations: [String] = []
        var arguments: [String] = []
        var columns: [String] = []
        for (parameter, placeholder) in zip(parameters, placeholders) {
            if parameter.isOutput {
                let value = placeholder.map { " = \(parameter.converted($0) ?? $0)" } ?? ""
                declarations.append("\(parameter.name) \(parameter.variableType)\(value)")
                arguments.append("\(parameter.name) = \(parameter.name) OUTPUT")
                columns.append("\(parameter.name) AS \(Self.columnName(String(parameter.name.drop { $0 == "@" })))")
            } else if let placeholder {
                // EXEC takes a variable but no expression, so a value it can't convert goes through one.
                if let converted = parameter.converted(placeholder) {
                    declarations.append("\(parameter.name) \(parameter.variableType) = \(converted)")
                    arguments.append("\(parameter.name) = \(parameter.name)")
                } else {
                    arguments.append("\(parameter.name) = \(placeholder)")
                }
            }
        }
        declarations.append("\(returnCode) int")
        columns.append("\(returnCode) AS \(Self.columnName(Self.returnCodeColumn))")
        let call = "EXEC \(returnCode) = \(routine)" + (arguments.isEmpty ? "" : " " + arguments.joined(separator: ", "))
        return """
            DECLARE \(declarations.joined(separator: ", "))
            \(call)
            SELECT \(columns.joined(separator: ", "))
            """
    }

    // Names compare without case on most collations, and a clash ends the batch with Msg 134.
    private var returnCodeVariable: String {
        let taken = Set(parameters.map { $0.name.lowercased() })
        var name = Self.returnCodeName
        while taken.contains(name) { name += "_" }
        return name
    }

    private static func columnName(_ name: String) -> String {
        SQLQuoting.identifier(name, quote: .bracket)
    }
}
