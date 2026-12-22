import Foundation
import TableProDuckDBCore

// A setting that lets a connection do more than read its database holds for one file. The file is kept beside it as the
// connection spells it, so a connection that names another file, changed here or on another device, reads the setting as off.
public struct FileBoundGrant: Sendable, Equatable {
    public let typeId: String
    public let fieldId: String
    public let pathFieldId: String
    let fileFieldId: String?
    public let modeFieldId: String?

    public static let duckDBFileAccess = FileBoundGrant(
        typeId: "DuckDB",
        fieldId: "duckdbAllowFileAccess",
        pathFieldId: "duckdbFileAccessPath",
        fileFieldId: "duckdbFilePath",
        modeFieldId: "duckdbMode"
    )

    public static let beancountLedgerPlugins = FileBoundGrant(
        typeId: "Beancount",
        fieldId: "beancountRunLedgerPlugins",
        pathFieldId: "beancountLedgerPluginsPath",
        fileFieldId: nil,
        modeFieldId: nil
    )

    public static let all: [FileBoundGrant] = [duckDBFileAccess, beancountLedgerPlugins]

    // DuckDB opens a file for an empty mode, so a form shows it as Local and a field shown for Local reads as shown.
    public static func modeAsRead(_ value: String?, of fieldId: String) -> String? {
        guard value?.isEmpty == true, all.contains(where: { $0.modeFieldId == fieldId }) else { return value }
        return DuckDBConnectionMode.local.rawValue
    }

    public static func of(typeId: String) -> FileBoundGrant? {
        all.first { $0.typeId == typeId }
    }

    // The setting a driver's failure says would have let the statement run, read from the engine's own text the driver
    // keeps as the failure's detail.
    public static func offered(byFailureDetail detail: String?) -> FileBoundGrant? {
        DuckDBFileAccessRefusal.matches(detail) ? duckDBFileAccess : nil
    }

    // The session context a host-run backup or restore sends before its statements, so a session kept from other
    // files reaches the ones it picked.
    public static func hostChosenPathsContext(_ paths: [String]) -> (id: String, value: String) {
        (DuckDBHostChosenPaths.sessionContextId, DuckDBHostChosenPaths.value(for: paths))
    }

    // Its file is in a field of its own on the Mac, while `database` holds the one the other platforms open.
    public var hasOwnFileField: Bool { fileFieldId != nil }

    // The file the Mac, Linux and Windows open: the engine's own field, else `database`.
    public func openedFile(database: String, fields: [String: String]) -> String? {
        guard let fileFieldId, let file = fields[fileFieldId], !file.isEmpty else {
            return databaseFile(database, fields: fields)
        }
        return opensLocalFile(fields) ? file : nil
    }

    // iOS opens `database` whatever the engine's own field says.
    public func databaseFile(_ database: String, fields: [String: String]) -> String? {
        opensLocalFile(fields) && !database.isEmpty ? database : nil
    }

    // With the DuckDB plugin's own parser, so a mode it does not know never reads as a file here.
    private func opensLocalFile(_ fields: [String: String]) -> Bool {
        guard let modeFieldId else { return true }
        return DuckDBConnectionMode(fieldValue: fields[modeFieldId]) == .local
    }

    // As stored: an older driver reads every mode but `remote` as a file, which it opens with nothing held back.
    public func unknownMode(in fields: [String: String]) -> String? {
        guard let modeFieldId, let mode = fields[modeFieldId], DuckDBConnectionMode(fieldValue: mode) == nil else {
            return nil
        }
        return mode
    }

    public func isGranted(in fields: [String: String], for file: String?) -> Bool {
        guard let file, !file.isEmpty, let granted = fields[pathFieldId] else { return false }
        // By its bytes, as the core compares it: `==` takes two spellings of é, which can name two files, as one.
        return fields[fieldId] == "true" && granted.utf8.elementsEqual(file.utf8)
    }

    // Both fields in one write, so neither is ever stored for the other's file.
    public func setting(_ isOn: Bool, for file: String?, in fields: [String: String]) -> [String: String] {
        var changed = fields
        let granted = isOn ? file.flatMap { $0.isEmpty ? nil : $0 } : nil
        changed[fieldId] = granted == nil ? "false" : "true"
        changed[pathFieldId] = granted
        return changed
    }

    // The fields as they read for `file`: a setting given for another one is off, and its file goes with it.
    public func settled(_ fields: [String: String], for file: String?) -> [String: String] {
        guard !isGranted(in: fields, for: file) else { return fields }
        var settled = fields
        if settled[fieldId] == "true" {
            settled[fieldId] = "false"
        }
        settled[pathFieldId] = nil
        return settled
    }

    // What the driver is given, which knows the setting alone.
    public func driverFields(_ fields: [String: String], for file: String?) -> [String: String] {
        var given = fields
        given[fieldId] = isGranted(in: fields, for: file) ? "true" : "false"
        given[pathFieldId] = nil
        return given
    }

    // Whether `fields`, as the driver is given them, hold back what a driver from before the setting would do: DuckDB's
    // opened every file with access, Beancount's ran every ledger's plugins. A database in memory holds no SQL anyone
    // else wrote, so nothing is held back there.
    public func restrictsDriver(database: String, fields: [String: String]) -> Bool {
        guard fields[fieldId] != "true", let file = openedFile(database: database, fields: fields) else { return false }
        return file != ":memory:"
    }
}
