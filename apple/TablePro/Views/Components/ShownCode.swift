//
//  ShownCode.swift
//  TablePro
//

import AppKit
import os
import SwiftUI
import TableProUIModels
import TableProUtilities

// The read-only code a tab shows (object source, a table's DDL, a trigger, a type's definition, a version). It has no
// bar of its own (CC-8): File > Save As exports it and File > Open in New Query Tab copies it into an editor.
struct ShownCode: Equatable {
    let text: String
    let fileName: String
    let queryTabTitle: String
    // What a new query tab starts with when it differs from what is shown: a trigger shows its definition and edits
    // its statement.
    var queryText: String?
    var database: String?
    var schema: String?
}

// The code on screen, one per tab, app-wide since tab ids are unique across windows. A pane registers what it shows
// while it is on screen; a later pane's registration wins, and a pane only takes back its own.
@MainActor
final class ShownCodeRegistry {
    static let shared = ShownCodeRegistry()

    private struct Entry {
        let owner: UUID
        let code: ShownCode
    }

    private var entries: [UUID: Entry] = [:]

    func code(forTab tabId: UUID?) -> ShownCode? {
        tabId.flatMap { entries[$0]?.code }
    }

    func show(_ code: ShownCode?, forTab tabId: UUID, owner: UUID) {
        guard let code, !code.text.isEmpty else {
            clear(tabId: tabId, owner: owner)
            return
        }
        entries[tabId] = Entry(owner: owner, code: code)
    }

    func clear(tabId: UUID, owner: UUID) {
        guard entries[tabId]?.owner == owner else { return }
        entries[tabId] = nil
    }
}

// The one export path for shown code and its one failure.
@MainActor
enum ShownCodeExport {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ShownCodeExport")

    static func export(
        _ code: ShownCode,
        window: NSWindow?,
        chooseURL: (String) async -> URL? = { await SQLFileService.showSavePanel(suggestedName: $0) },
        write: (String, URL) async throws -> Void = { try await SQLFileService.writeFile(content: $0, to: $1, encoding: .utf8) }
    ) async -> URL? {
        guard let url = await chooseURL(code.fileName) else { return nil }
        do {
            try await write(code.text, url)
            return url
        } catch {
            logger.error("Export failed: \(error.publicLogShape, privacy: .public)")
            AlertHelper.showError(failure(error, fileName: url.lastPathComponent), window: window)
            return nil
        }
    }

    static func failure(_ error: Error, fileName: String) -> ErrorPresentation {
        let title = String(format: String(localized: "Couldn't Export “%@”"), fileName)
        return ErrorPresentationMapper.presentation(for: error, title: title, canEditConnection: false)
            ?? ErrorPresentation(title: title, message: error.localizedDescription)
    }
}

extension EnvironmentValues {
    // The editor tab a pane is drawn for, set where the tab's content is built; its hosting root can be its own.
    @Entry var shownCodeTabId: UUID?
}

private struct ShownCodeRegistration: ViewModifier {
    let code: ShownCode?

    @Environment(\.shownCodeTabId) private var tabId
    @State private var owner = UUID()
    @State private var registeredTabId: UUID?

    private struct Key: Equatable {
        let code: ShownCode?
        let tabId: UUID?
    }

    // One container around the content, so a pane that swaps its loading state for its code is one appearance; the
    // task follows both the code and the tab it belongs to.
    func body(content: Content) -> some View {
        ZStack { content }
            .task(id: Key(code: code, tabId: tabId)) { register() }
            .onDisappear {
                guard let registeredTabId else { return }
                ShownCodeRegistry.shared.clear(tabId: registeredTabId, owner: owner)
            }
    }

    private func register() {
        if let registeredTabId, registeredTabId != tabId {
            ShownCodeRegistry.shared.clear(tabId: registeredTabId, owner: owner)
        }
        registeredTabId = tabId
        guard let tabId else { return }
        ShownCodeRegistry.shared.show(code, forTab: tabId, owner: owner)
    }
}

extension View {
    func showsCode(_ code: ShownCode?) -> some View {
        modifier(ShownCodeRegistration(code: code))
    }
}
