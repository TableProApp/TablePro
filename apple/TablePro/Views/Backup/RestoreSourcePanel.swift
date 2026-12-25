//
//  RestoreSourcePanel.swift
//  TablePro
//

import AppKit
import TableProPluginKit
import UniformTypeIdentifiers

// The restore file choice, shared by File > Restore Database and the restore sheet's Change File and drop.
@MainActor
internal enum RestoreSourcePanel {
    // DuckDB restores a .duckdb file or a folder of Parquet.
    internal static func acceptsFolder(for type: DatabaseType) -> Bool {
        NativeDumpRegistry.formats(for: type).contains { $0.producesDirectory }
    }

    internal static func choose(for type: DatabaseType, window: NSWindow?) async -> URL? {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = contentTypes(for: type)
        panel.canChooseFiles = true
        panel.canChooseDirectories = acceptsFolder(for: type)
        panel.title = String(localized: "Choose Backup File")
        panel.prompt = String(localized: "Choose")
        panel.message = message(for: type)

        let response: NSApplication.ModalResponse
        if let window = AlertHelper.resolveWindow(window) {
            response = await panel.beginSheetModal(for: window)
        } else {
            response = panel.runModal()
        }
        guard response == .OK else { return nil }
        return panel.url
    }

    private static func contentTypes(for type: DatabaseType) -> [UTType] {
        let extensions = NativeDumpRegistry.formats(for: type)
            .map(\.fileExtension)
            .filter { !$0.isEmpty }
        let types = extensions.compactMap { UTType(filenameExtension: $0) }
        guard acceptsFolder(for: type) else { return types + [.data] }
        return types + [.folder, .data]
    }

    private static func message(for type: DatabaseType) -> String {
        let descriptions = NativeDumpRegistry.formats(for: type)
            .map(\.contentDescription)
            .filter { !$0.isEmpty }
        guard let joined = descriptions.formatted(.list(type: .or)).nilIfEmpty else {
            return String(localized: "Select a backup this engine's own tool wrote.")
        }
        return String(format: String(localized: "Select a backup this connection's engine wrote: %@."), joined)
    }
}
