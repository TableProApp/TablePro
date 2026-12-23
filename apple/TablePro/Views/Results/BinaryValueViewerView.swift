//
//  BinaryValueViewerView.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProTheme

internal enum BinaryValueViewMode: CaseIterable, Hashable {
    case tree
    case text
    case hex
}

internal struct BinaryValueViewerView: View {
    // A value window's toolbar holds the views, which exist only once the value decodes.
    struct WindowSwitcher {
        let modes: CurrentValueSubject<Int, Never>
        let isDecoded: CurrentValueSubject<Bool, Never>
    }

    @ObservedObject private var themeEngine = ThemeEngine.shared
    let data: Data
    let format: BinaryValueFormat
    // Nil keeps the switcher in a bar over the content, where the view is part of a larger one.
    let windowSwitcher: WindowSwitcher?

    @State private var viewMode: BinaryValueViewMode = .tree
    @State private var document: BinaryValueDocument?
    @State private var hexDump = ""
    @State private var decodedKey: TaskKey?
    @State private var searchText = ""
    @State private var schemaRevision = 0

    init(data: Data, format: BinaryValueFormat, windowSwitcher: WindowSwitcher? = nil) {
        self.data = data
        self.format = format
        self.windowSwitcher = windowSwitcher
    }

    static var modeTitles: [String] {
        [String(localized: "Tree"), String(localized: "Text"), String(localized: "Hex")]
    }

    var body: some View {
        chromed
            .task(id: TaskKey(data: data, format: format, schemaRevision: schemaRevision)) {
                await decode()
            }
            // Matched on the format, not the document: a decode still running may be about to report it missing.
            .onReceive(NotificationCenter.default.publisher(for: AvroSchemaStore.didRestoreSchema).receive(on: RunLoop.main)) { notification in
                guard case .avro(let schemaID) = format,
                      notification.userInfo?[AvroSchemaStore.schemaIDKey] as? String == schemaID else { return }
                schemaRevision += 1
            }
            .onReceive(NotificationCenter.default.publisher(for: ProtobufSchemaStore.didRestoreSchema).receive(on: RunLoop.main)) { notification in
                guard case .protobufSchema(let schemaID, _) = format,
                      notification.userInfo?[ProtobufSchemaStore.schemaIDKey] as? String == schemaID else { return }
                schemaRevision += 1
            }
            .onReceive(NotificationCenter.default.publisher(for: SchemaRegistryCache.didChange).receive(on: RunLoop.main)) { notification in
                guard case .schemaRegistry(let connectionID) = format,
                      notification.userInfo?[SchemaRegistryCache.connectionIDKey] as? UUID == connectionID else { return }
                schemaRevision += 1
            }
    }

    @ViewBuilder
    private var chromed: some View {
        if let windowSwitcher {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .onReceive(windowSwitcher.modes) { index in
                    let modes = BinaryValueViewMode.allCases
                    let mode = modes.indices.contains(index) ? modes[index] : .tree
                    if mode != viewMode { viewMode = mode }
                }
                .onChange(of: isDecoded) { windowSwitcher.isDecoded.send($0) }
        } else {
            VStack(spacing: 0) {
                toolbar
                Divider()
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private struct TaskKey: Equatable {
        let data: Data
        let format: BinaryValueFormat
        let schemaRevision: Int
    }

    // MARK: - Toolbar

    private var toolbar: some View {
        HStack(spacing: 8) {
            if isDecoded {
                Picker("View Mode", selection: $viewMode) {
                    Text(String(localized: "Tree")).tag(BinaryValueViewMode.tree)
                    Text(String(localized: "Text")).tag(BinaryValueViewMode.text)
                    Text(String(localized: "Hex")).tag(BinaryValueViewMode.hex)
                }
                .viewSwitcherStyle()
                .labelsHidden()
                .fixedSize()
                .accessibilityIdentifier("binary-viewer-mode-picker")
            } else {
                Text(format.displayName)
                    .font(.headline)
            }
            Spacer()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    private var isDecoded: Bool {
        if case .decoded? = document { return true }
        return false
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        switch document {
        case nil:
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .valueStandInBackground()
        case .failed(let error)?:
            VStack(spacing: 0) {
                failureBanner(error)
                Divider()
                hexBody
            }
        case .missingSchema?:
            VStack(spacing: 0) {
                banner(missingSchemaMessage, systemImage: "questionmark.folder")
                Divider()
                hexBody
            }
        case .registryUnavailable(let schemaID, let reason)?:
            VStack(spacing: 0) {
                banner(
                    String(
                        format: String(localized: "Schema %lld could not be read from the Schema Registry. %@ Showing the stored bytes."),
                        Int(schemaID),
                        reason
                    ),
                    systemImage: "exclamationmark.triangle"
                )
                Divider()
                hexBody
            }
        case .decoded(let tree, let text, let note)?:
            VStack(spacing: 0) {
                if let note {
                    noteBanner(note)
                    Divider()
                }
                switch viewMode {
                case .tree:
                    treeBody(tree)
                case .text:
                    textBody(text)
                case .hex:
                    hexBody
                }
            }
        }
    }

    @ViewBuilder
    private func treeBody(_ tree: BinaryValueTree) -> some View {
        switch tree {
        case .json(let root):
            JSONTreeView(rootNode: root, searchText: $searchText)
        case .protobuf(let root):
            FilterableTreeView(
                rootNode: root,
                searchText: $searchText,
                fullValueModeName: String(localized: "Text")
            )
        case .php(let root):
            FilterableTreeView(
                rootNode: root,
                searchText: $searchText,
                fullValueModeName: String(localized: "Text")
            )
        }
    }

    private func textBody(_ text: String) -> some View {
        ScrollView {
            Text(text)
                .font(themeEngine.valueFontSwiftUI)
                .themeForeground(.editorText, native: .primary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(10)
        }
        .themeBackground(.editorBackground, native: Color.clear)
    }

    // The dump alone: HexEditorBody brings a Close button the popover, window and inspector each own.
    private var hexBody: some View {
        HexDumpDisplayView(text: hexDump, font: themeEngine.valueFont)
    }

    private var missingSchemaMessage: String {
        if case .protobufSchema = format {
            return String(localized: "This Mac no longer has the schema chosen for this column, so the stored bytes show. Choose it again with Display As > Protobuf Schema…")
        }
        return String(localized: "This Mac no longer has the schema chosen for this column, so the stored bytes show. Choose it again with Display As > Avro Schema…")
    }

    private func failureBanner(_ error: BinaryValueDecodeError) -> some View {
        banner(
            String(format: String(localized: "Not valid %@. %@ Showing the stored bytes."), format.displayName, error.reason),
            systemImage: "exclamationmark.triangle"
        )
    }

    private func noteBanner(_ note: String) -> some View {
        banner(note, systemImage: "info.circle")
    }

    private func banner(_ message: String, systemImage: String) -> some View {
        Label(message, systemImage: systemImage)
            .font(.callout)
            .foregroundStyle(.secondary)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
    }

    // MARK: - Decode

    // A pane added back restarts the task with the same key.
    private func decode() async {
        let key = TaskKey(data: data, format: format, schemaRevision: schemaRevision)
        guard decodedKey != key else { return }
        let data = data
        let format = format
        // A new value never shows the last one's document while its schema is fetched.
        if decodedKey?.data != data || decodedKey?.format != format {
            document = nil
            hexDump = ""
        }
        if case .schemaRegistry(let connectionID) = format, let schemaID = try? SchemaRegistryFrame.schemaID(data) {
            _ = await SchemaRegistryCache.shared.schema(connectionID: connectionID, schemaID: schemaID)
            guard !Task.isCancelled else { return }
        }
        let (decoded, dump) = await Task.detached(priority: .userInitiated) {
            (
                BinaryValueDecoding.document(data, format: format),
                data.formattedAsHexDump() ?? ""
            )
        }.value
        guard !Task.isCancelled else { return }
        document = decoded
        hexDump = dump
        decodedKey = key
    }
}
