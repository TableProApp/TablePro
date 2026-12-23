//
//  BackupPlanForm.swift
//  TablePro
//

import AppKit
import SwiftUI
import UniformTypeIdentifiers

// What to include, the format and the folder, on one form: a save panel as a sub-sheet over a database picker made
// the user answer "which database" before seeing anything about the file, with no way back.
internal struct BackupPlanForm: View {
    @ObservedObject internal var model: BackupScopeModel
    internal let formats: [NativeDumpDescriptor.ArchiveFormat]
    @Binding internal var formatId: String
    @Binding internal var directory: URL
    // The database the window is on, the one that can still be backed up when the list cannot be read.
    internal let currentDatabase: String?
    internal let onReload: () -> Void

    @State private var hostWindow: NSWindow?

    // An engine that cannot narrow says so from the start, because the picker being off is the
    // thing the user needs told. An engine that can says nothing until the selection is actually
    // narrower than the whole database.
    private var caveat: String? {
        guard model.objectScope.allowsNarrowing else {
            return model.objectScope.narrowedCaveat
        }
        guard model.isNarrowed else { return nil }
        return model.objectScope.narrowedCaveat
    }

    internal var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            scopeSection
                .frame(minHeight: 220, maxHeight: .infinity)
            settingsSection
        }
        .frame(minWidth: 480, idealWidth: 520, minHeight: 360, idealHeight: 420)
        .background { WindowAccessor { window in hostWindow = window } }
    }

    @ViewBuilder
    private var scopeSection: some View {
        if model.isLoadingDatabases {
            StatePane(.loading(.init(title: String(localized: "Loading databases…"))))
        } else if let failure = model.loadFailure {
            StatePane(.failed(.init(
                title: String(localized: "Couldn't Load the Databases"),
                message: failure,
                primary: PaneAction(
                    String(localized: "Try Again"), identifier: "backup-databases-retry", perform: onReload
                ),
                secondary: currentDatabase.map { database in
                    [PaneAction(
                        String(format: String(localized: "Use Only \u{201C}%@\u{201D}"), database),
                        identifier: "backup-databases-use-current"
                    ) { model.useOnly(database: database) }]
                } ?? [],
                messageIdentifier: "backup-databases-error"
            )))
        } else {
            BackupScopeTreeView(model: model) { database in
                Task { await model.loadObjects(for: database) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var settingsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let caveat {
                Label(caveat, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Form {
                if formats.count > 1 {
                    Picker(String(localized: "Format:"), selection: $formatId) {
                        ForEach(formats) { option in
                            Text(option.contentDescription).tag(option.id)
                        }
                    }
                    .pickerStyle(.menu)
                }
                LabeledContent(String(localized: "Save to:")) {
                    HStack(spacing: 8) {
                        PathControl(
                            path: directory.path(percentEncoded: false),
                            accessibilityLabel: String(localized: "Save to"),
                            accepts: .folders
                        ) { path in
                            directory = URL(fileURLWithPath: path, isDirectory: true)
                        }
                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        .help(directory.path(percentEncoded: false))
                        .accessibilityIdentifier("backup-directory")
                        Button(String(localized: "Choose\u{2026}")) {
                            Task { await chooseDirectory() }
                        }
                    }
                }
            }
            .formStyle(.columns)
        }
    }

    // A folder, never a file: each file is named from its database and time, so several land side by side.
    // `canChooseFiles` and `canChooseDirectories` go after `allowedContentTypes`, which macOS 27 rewrites them from.
    @MainActor
    private func chooseDirectory() async {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.folder]
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.directoryURL = directory
        panel.title = String(localized: "Choose Backup Folder")
        panel.prompt = String(localized: "Choose")
        panel.message = String(localized: "Every database you picked is written into this folder.")

        let response: NSApplication.ModalResponse
        if let window = AlertHelper.resolveWindow(hostWindow) {
            response = await panel.beginSheetModal(for: window)
        } else {
            response = panel.runModal()
        }
        guard response == .OK, let url = panel.url else { return }
        directory = url
    }
}
