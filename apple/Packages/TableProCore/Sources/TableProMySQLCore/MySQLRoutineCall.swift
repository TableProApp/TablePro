import Foundation

/// The statements that call one stored routine with values from a form.
///
/// A procedure's `OUT` and `INOUT` arguments have to be user variables, and only a statement on the same session can
/// read them back, so the call is up to three statements the caller sends over one lease.
public struct MySQLRoutineCall: Sendable, Equatable {
    public enum Mode: String, Sendable {
        case input = "IN"
        case output = "OUT"
        case inputOutput = "INOUT"
    }

    public struct Parameter: Sendable, Equatable {
        public let name: String
        public let mode: Mode
        public let typeName: String

        // A function's parameters have no mode in the catalog, and all of them are inputs.
        public init(name: String, mode: String?, typeName: String) {
            self.name = name
            self.mode = mode.flatMap { Mode(rawValue: $0.uppercased()) } ?? .input
            self.typeName = typeName
        }
    }

    private static let spatialTypes: Set<String> = [
        "geometry", "point", "linestring", "polygon", "multipoint", "multilinestring", "multipolygon",
        "geometrycollection", "geomcollection"
    ]

    public let schema: String?
    public let name: String
    public let isFunction: Bool
    public let parameters: [Parameter]

    public init(schema: String?, name: String, isFunction: Bool, parameters: [Parameter]) {
        self.schema = schema
        self.name = name
        self.isFunction = isFunction
        self.parameters = parameters
    }

    /// `markers` runs parallel to `parameters`. A parameter without one passes NULL.
    public func statement(markers: [String?]) -> String {
        let values = parameters.indices.map { index -> String in
            guard markers.indices.contains(index), let marker = markers[index] else { return "NULL" }
            return Self.value(":\(marker)", typeName: parameters[index].typeName)
        }
        let routine = MySQLObjectQueries.qualifiedIdentifier(schema: schema, name: name)
        guard !isFunction else {
            return "SELECT \(routine)(\(values.joined(separator: ", "))) AS \(MySQLObjectQueries.quoteIdentifier(name));"
        }

        var statements: [String] = []
        let assigned = parameters.indices.filter { parameters[$0].mode == .inputOutput }
        if !assigned.isEmpty {
            let assignments = assigned.map { "\(Self.variable(parameters[$0].name)) = \(values[$0])" }
            statements.append("SET \(assignments.joined(separator: ", "));")
        }
        let arguments = parameters.indices.map {
            parameters[$0].mode == .input ? values[$0] : Self.variable(parameters[$0].name)
        }
        statements.append("CALL \(routine)(\(arguments.joined(separator: ", ")));")
        let outputs = parameters.filter { $0.mode != .input }
        if !outputs.isEmpty {
            let columns = outputs.map { "\(Self.variable($0.name)) AS \(MySQLObjectQueries.quoteIdentifier($0.name))" }
            statements.append("SELECT \(columns.joined(separator: ", "));")
        }
        return statements.joined(separator: "\n")
    }

    // Every value arrives as text. A BIT parameter stores the text's bytes and refuses `5` with 1406, and a spatial
    // one wants the server's own binary form.
    static func value(_ marker: String, typeName: String) -> String {
        let base = typeName.lowercased().prefix { $0.isLetter }
        if base == "bit" { return "CAST(\(marker) AS UNSIGNED)" }
        if spatialTypes.contains(String(base)) { return "ST_GeomFromText(\(marker))" }
        return marker
    }

    static func variable(_ name: String) -> String {
        let isPlain = !name.isEmpty && name.utf8.allSatisfy {
            (UInt8(ascii: "a")...UInt8(ascii: "z")).contains($0) || (UInt8(ascii: "A")...UInt8(ascii: "Z")).contains($0)
                || (UInt8(ascii: "0")...UInt8(ascii: "9")).contains($0) || $0 == UInt8(ascii: "_")
        }
        return "@" + (isPlain ? name : MySQLObjectQueries.quoteIdentifier(name))
    }
}
