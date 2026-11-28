//
//  LocalCredentialPrompt.swift
//  TablePro
//

import AppKit
import Foundation

@MainActor
internal enum LocalCredentialPrompt {
    internal static func ask(_ question: LocalCredentialQuestion) async -> ConsentAnswer {
        await AlertHelper.askConsent(
            title: title(for: question),
            message: message(for: question),
            confirmButton: question.signsIn ? String(localized: "Sign In") : String(localized: "Open"),
            window: NSApp.keyWindow
        )
    }

    // A row that only opens files here signs in nowhere, so it asks about the file.
    internal static func title(for question: LocalCredentialQuestion) -> String {
        question.signsIn
            ? String(localized: "Sign In with Credentials from This Mac?")
            : String(localized: "Open a Database File on This Mac?")
    }

    internal static func message(for question: LocalCredentialQuestion) -> String {
        let name = LoadableExtensionPrompt.singleLine(question.connectionName)
        let destination = LoadableExtensionPrompt.singleLine(question.destination)
        let summary: String
        switch (question.opensFile, question.uses.isEmpty) {
        case (true, true):
            summary = String(format: String(localized: "Connection “%1$@” opens the database file %2$@ on this Mac."), name, destination)
        case (true, false):
            summary = String(
                format: String(localized: "Connection “%1$@” opens the database file %2$@ on this Mac, and uses these from this Mac:"),
                name,
                destination
            )
        case (false, _):
            summary = String(
                format: String(localized: "Connection “%1$@” signs in to %2$@ with credentials stored on this Mac:"),
                name,
                destination
            )
        }
        let uses = question.uses.isEmpty ? nil : question.uses.map(LoadableExtensionPrompt.singleLine).joined(separator: "\n")
        let warning = question.signsIn
            ? String(localized: "Allow this only if you trust where the connection signs in.")
            : String(localized: "Allow this only if you trust the file the connection opens.")
        return [summary, uses, originLine(question.origin, signsIn: question.signsIn), warning]
            .compactMap { $0 }
            .joined(separator: "\n\n")
    }

    // A row that signs in nowhere only opens a file, so the line names the file, not a server.
    private static func originLine(_ origin: ConnectionOrigin, signsIn: Bool) -> String? {
        switch (origin, signsIn) {
        case (.thisMac, _):
            nil
        case (.synced, _):
            String(localized: "This connection arrived through iCloud from another device.")
        case (.imported, true):
            String(localized: "This connection was imported, so someone else may have chosen the server and how it signs in.")
        case (.imported, false):
            String(localized: "This connection was imported, so someone else may have chosen the database file it opens.")
        case (.link, true):
            String(localized: "This connection was opened from a link, so its sender chose the server and how it signs in.")
        case (.link, false):
            String(localized: "This connection was opened from a link, so its sender chose the database file it opens.")
        case (.linkedFolder, true):
            String(localized: "This connection comes from a file in a linked folder, so its author chose the server and how it signs in.")
        case (.linkedFolder, false):
            String(localized: "This connection comes from a file in a linked folder, so its author chose the database file it opens.")
        case (.teamLibrary, true):
            String(localized: "This connection comes from your team library, so a teammate chose the server and how it signs in.")
        case (.teamLibrary, false):
            String(localized: "This connection comes from your team library, so a teammate chose the database file it opens.")
        }
    }
}
