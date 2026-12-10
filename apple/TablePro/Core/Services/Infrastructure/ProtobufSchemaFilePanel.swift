//
//  ProtobufSchemaFilePanel.swift
//  TablePro
//

import AppKit

internal struct ProtobufSchemaChoice {
    let contents: Data
    let message: String
}

// Any extension: a descriptor set has none of its own, so the validate hook refuses a file that is not a schema. The
// message to decode with is the panel's accessory, filled from the selected file, so no second dialog follows.
@MainActor
internal enum ProtobufSchemaFilePanel {
    static func chooseSchema(in window: NSWindow) async -> ProtobufSchemaChoice? {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = []
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = String(localized: "Choose Schema")
        panel.message = String(localized: "Choose the .proto file or descriptor set the values in this column were written with.")
        let gate = ProtobufSchemaFileGate()
        panel.delegate = gate
        panel.accessoryView = gate.accessory
        panel.isAccessoryViewDisclosed = true
        let response = await panel.presentAsSheet(for: window)
        guard response == .OK, let contents = gate.contents, let schema = gate.schema,
              let message = gate.chosenMessage(in: schema) else { return nil }
        return ProtobufSchemaChoice(contents: contents, message: message)
    }
}

@MainActor
private final class ProtobufSchemaFileGate: NSObject, NSOpenSavePanelDelegate {
    private(set) var contents: Data?
    private(set) var schema: ProtobufSchema?
    private let popUp = NSPopUpButton(frame: .zero, pullsDown: false)
    private let label = NSTextField(labelWithString: String(localized: "Message:"))
    let accessory = NSStackView()

    override init() {
        super.init()
        popUp.setAccessibilityLabel(String(localized: "Message"))
        accessory.orientation = .horizontal
        accessory.spacing = 8
        accessory.edgeInsets = NSEdgeInsets(top: 10, left: 20, bottom: 10, right: 20)
        accessory.addArrangedSubview(label)
        accessory.addArrangedSubview(popUp)
        accessory.isHidden = true
    }

    // The file defines the messages to pick from; one message needs no choice, so the row hides.
    func panelSelectionDidChange(_ sender: Any?) {
        guard let url = (sender as? NSOpenPanel)?.url, let parsed = Self.parse(url) else {
            show(nil)
            return
        }
        show(parsed)
    }

    func chosenMessage(in schema: ProtobufSchema) -> String? {
        let names = schema.messageNames
        guard names.count > 1 else { return names.first }
        return popUp.titleOfSelectedItem.flatMap { names.contains($0) ? $0 : nil } ?? schema.rootMessages.first
    }

    func panel(_ sender: Any, validate url: URL) throws {
        let name = url.lastPathComponent
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        guard size <= ProtobufSchemaStore.maxFileBytes, let data = try? Data(contentsOf: url) else {
            throw ProtobufSchemaFileError(fileName: name, reason: String(localized: "The file is larger than any schema."))
        }
        do {
            schema = try ProtobufSchema.parse(data)
        } catch {
            throw ProtobufSchemaFileError(fileName: name, reason: ((error as? ProtobufSchemaError) ?? .notASchema).reason)
        }
        contents = data
    }

    private func show(_ schema: ProtobufSchema?) {
        let names = schema?.messageNames ?? []
        guard names.count > 1 else {
            accessory.isHidden = true
            return
        }
        let previous = popUp.titleOfSelectedItem
        popUp.removeAllItems()
        popUp.addItems(withTitles: names)
        if let previous, names.contains(previous) {
            popUp.selectItem(withTitle: previous)
        } else if let root = schema?.rootMessages.first {
            popUp.selectItem(withTitle: root)
        }
        accessory.isHidden = false
    }

    private static func parse(_ url: URL) -> ProtobufSchema? {
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        guard size <= ProtobufSchemaStore.maxFileBytes, let data = try? Data(contentsOf: url) else { return nil }
        return try? ProtobufSchema.parse(data)
    }
}

private struct ProtobufSchemaFileError: LocalizedError {
    let fileName: String
    let reason: String

    var errorDescription: String? {
        String(format: String(localized: "“%@” is not a usable Protobuf schema."), fileName)
    }

    var recoverySuggestion: String? {
        reason
    }
}
