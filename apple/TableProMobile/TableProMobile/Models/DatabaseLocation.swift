import Foundation

// Where a table or a query runs, as a title, a window and a confirmation name it. An engine without schemas has none
// here, and a database is nil where the app does not know which one the session is in.
nonisolated struct DatabaseLocation: Equatable, Sendable {
    let connectionName: String
    let database: String?
    let schema: String?

    init(connectionName: String, database: String?, schema: String?) {
        self.connectionName = connectionName
        self.database = database.flatMap { $0.isEmpty ? nil : $0 }
        self.schema = schema.flatMap { $0.isEmpty ? nil : $0 }
    }

    // Under a title that is the connection's own name.
    var underConnection: String? {
        Self.joined([database, schema])
    }

    // Under a table or the query editor. The connection stands in for a database nothing names, as a SQLite file.
    var underObject: String? {
        Self.joined([database ?? connectionName, schema])
    }

    var windowTitle: String {
        guard let database else { return connectionName }
        return String(format: String(localized: "%1$@: %2$@"), connectionName, database)
    }

    // Follows what a confirmation says about a table.
    var confirmationSentence: String? {
        switch (database, schema) {
        case (let database?, let schema?):
            String(format: String(localized: "It is in the schema “%1$@” of the database “%2$@”."), schema, database)
        case (let database?, nil):
            String(format: String(localized: "It is in the database “%@”."), database)
        case (nil, let schema?):
            String(format: String(localized: "It is in the schema “%@”."), schema)
        case (nil, nil):
            nil
        }
    }

    func confirming(_ message: String) -> String {
        [message, confirmationSentence].compactMap { $0 }.joined(separator: " ")
    }

    private static func joined(_ parts: [String?]) -> String? {
        let named = parts.compactMap { $0 }.filter { !$0.isEmpty }
        guard let first = named.first else { return nil }
        return named.dropFirst().reduce(first) { line, part in
            String(format: String(localized: "%1$@, %2$@"), line, part)
        }
    }
}
