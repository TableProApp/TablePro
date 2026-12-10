//
//  ConnectionTagEditor.swift
//  TablePro
//

import AppKit
import os
import SwiftUI

// Tags are a set the person names, so they edit as tokens: type to complete or create one, Delete to remove one. A
// token's menu holds Finder's tag commands; the pull-down beside the field turns tags on and off.
struct ConnectionTagEditor: View {
    @Binding var tagIds: [UUID]
    @State private var allTags: [ConnectionTag] = []
    @State private var pendingDeletion: TagDeletion?
    @State private var focusRequest = 0

    private let tagStorage = TagStorage.shared
    private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionTagEditor")

    private var selectedTags: [ConnectionTag] {
        tagIds.compactMap { id in allTags.first { $0.id == id } }
    }

    var body: some View {
        HStack(spacing: 6) {
            ConnectionTagTokenField(
                tokens: selectedTags.map(\.name),
                completions: allTags.map(\.name),
                focusRequest: focusRequest,
                menuTag: { name in allTags.first { $0.name == name } },
                onChange: applyTokens,
                onCommand: perform
            )
            tagMenu
        }
        .task { allTags = tagStorage.loadTags() }
        // A rename or delete in another window reaches these tokens, which resolve by id, before the next edit here.
        .onReceive(AppEvents.shared.connectionUpdated) { _ in allTags = tagStorage.loadTags() }
        .alert(
            pendingDeletion.map { String(format: String(localized: "Delete the tag “%@”?"), $0.tag.name) } ?? "",
            isPresented: Binding(
                get: { pendingDeletion != nil },
                set: { if !$0 { pendingDeletion = nil } }
            ),
            presenting: pendingDeletion
        ) { deletion in
            Button(String(localized: "Delete"), role: .destructive) { deleteTag(deletion.tag) }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: { deletion in
            if deletion.connectionCount > 0 {
                Text("It is removed from ^[\(deletion.connectionCount) connection](inflect: true). This cannot be undone.")
            } else {
                Text("No saved connection uses it. This cannot be undone.")
            }
        }
    }

    // Resolves against the store as it is now: another window or iCloud may have added a tag since
    // this form loaded. Returns the names that ended up selected, so the field drops one that failed.
    private func applyTokens(_ names: [String]) -> [String] {
        allTags = tagStorage.loadTags()
        let ids: [UUID] = ConnectionTagTokens.resolve(names, among: allTags).compactMap { entry in
            switch entry {
            case .existing(let id):
                return id
            case .new(let name):
                return createTag(named: name)
            }
        }
        allTags = tagStorage.loadTags()
        if ids != tagIds { tagIds = ids }
        return ids.compactMap { id in allTags.first { $0.id == id }?.name }
    }

    private func createTag(named name: String) -> UUID? {
        let tag = ConnectionTag(name: name, isPreset: false, color: .gray)
        do {
            try tagStorage.addTag(tag)
            return tag.id
        } catch TagStorageError.duplicateName {
            return tagStorage.loadTags().first { $0.name.lowercased() == name }?.id
        } catch {
            Self.logger.error("Could not create a tag from the token field: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    // AppKit on purpose: a SwiftUI menu drops a toggle's icon, and the tag's color is half of what the item says.
    private var tagMenu: some View {
        TagPullDownButton(
            tags: allTags,
            selected: Set(tagIds),
            onToggle: { tag in tagIds.contains(tag.id) ? toggleOff(tag.id) : toggleOn(tag.id) },
            onNewTag: { focusRequest += 1 },
            onDelete: { tag in confirmDeletion(of: tag) }
        )
        .fixedSize()
        .help(Text("Choose Tags"))
        .accessibilityIdentifier("connection-form-tags")
    }

    private func toggleOn(_ id: UUID) {
        guard !tagIds.contains(id) else { return }
        var ids = tagIds
        ids.append(id)
        tagIds = ids
    }

    private func toggleOff(_ id: UUID) {
        tagIds = tagIds.filter { $0 != id }
    }

    private func perform(_ command: TagTokenCommand) {
        allTags = tagStorage.loadTags()
        switch command {
        case .remove(let name):
            guard let tag = allTags.first(where: { $0.name == name }) else { return }
            toggleOff(tag.id)
        case .setColor(let name, let color):
            guard let tag = allTags.first(where: { $0.name == name }) else { return }
            update(tag) { $0.color = color }
        case .rename(let name):
            guard let tag = allTags.first(where: { $0.name == name }) else { return }
            Task { await rename(tag) }
        case .delete(let name):
            guard let tag = allTags.first(where: { $0.name == name }) else { return }
            confirmDeletion(of: tag)
        }
    }

    private func update(_ tag: ConnectionTag, _ change: (inout ConnectionTag) -> Void) {
        do {
            try tagStorage.updateTag(tag.id, change)
        } catch {
            AlertHelper.showError(error, title: String(format: String(localized: "Couldn't Change the Tag “%@”"), tag.name), window: NSApp.keyWindow)
        }
        allTags = tagStorage.loadTags()
    }

    private func rename(_ tag: ConnectionTag) async {
        guard let name = await TagRenamePrompt.ask(for: tag.name, window: NSApp.keyWindow), name != tag.name else { return }
        update(tag) { $0.name = name }
    }

    // The tag goes from every connection at once and Cancel in the editor cannot bring it back.
    private func confirmDeletion(of tag: ConnectionTag) {
        let count = ConnectionStorage.shared.loadConnections().filter { $0.tagIds.contains(tag.id) }.count
        pendingDeletion = TagDeletion(tag: tag, connectionCount: count)
    }

    private func deleteTag(_ tag: ConnectionTag) {
        tagIds = tagIds.filter { $0 != tag.id }
        tagStorage.deleteTag(tag, clearingFrom: .shared)
        allTags = tagStorage.loadTags()
    }
}

private struct TagDeletion {
    let tag: ConnectionTag
    let connectionCount: Int
}

// Finder's Rename Tag edits the name in place; a token field has no place to edit a tag every connection shares.
@MainActor
private enum TagRenamePrompt {
    static func ask(for name: String, window: NSWindow?) async -> String? {
        let field = NSTextField(string: name)
        field.placeholderString = String(localized: "Tag name")
        field.frame = NSRect(x: 0, y: 0, width: 240, height: field.fittingSize.height)
        let result = await AlertHelper.ask(
            AlertContent(
                title: String(format: String(localized: "Rename Tag “%@”"), LoadableExtensionPrompt.singleLine(name)),
                message: String(localized: "Every connection with this tag shows the new name."),
                kind: .command(String(localized: "Rename")),
                accessory: field,
                style: .informational
            ),
            in: window
        )
        guard result.answer == 0 else { return nil }
        let renamed = ConnectionTagTokens.normalized(field.stringValue)
        return renamed.isEmpty ? nil : renamed
    }
}

// A pull-down whose items carry a checkmark for a tag on this connection and the tag's color, as Finder's Tags menu does.
private struct TagPullDownButton: NSViewRepresentable {
    let tags: [ConnectionTag]
    let selected: Set<UUID>
    let onToggle: (ConnectionTag) -> Void
    let onNewTag: () -> Void
    let onDelete: (ConnectionTag) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> NSPopUpButton {
        let button = NSPopUpButton(frame: .zero, pullsDown: true)
        button.isBordered = false
        button.setAccessibilityLabel(String(localized: "Choose Tags"))
        return button
    }

    func updateNSView(_ button: NSPopUpButton, context: Context) {
        context.coordinator.onToggle = onToggle
        context.coordinator.onNewTag = onNewTag
        context.coordinator.onDelete = onDelete
        let menu = NSMenu()
        menu.autoenablesItems = false
        let title = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        title.image = NSImage(systemSymbolName: "tag", accessibilityDescription: String(localized: "Choose Tags"))
        menu.addItem(title)
        for tag in tags {
            let item = NSMenuItem(title: tag.name, action: #selector(Coordinator.toggle(_:)), keyEquivalent: "")
            item.target = context.coordinator
            item.representedObject = tag
            item.state = selected.contains(tag.id) ? .on : .off
            item.setInformativeImage(ConnectionLibrarySymbols.tagImage(for: tag.color))
            menu.addItem(item)
        }
        menu.addItem(.separator())
        let newTag = NSMenuItem(title: String(localized: "New Tag…"), action: #selector(Coordinator.newTag(_:)), keyEquivalent: "")
        newTag.target = context.coordinator
        menu.addItem(newTag)
        // A tag no connection here carries can still be deleted, with its usage count asked first.
        let custom = tags.filter { !$0.isPreset }
        if !custom.isEmpty {
            let deleteItem = NSMenuItem(title: String(localized: "Delete Tag"), action: nil, keyEquivalent: "")
            let submenu = NSMenu()
            for tag in custom {
                let item = NSMenuItem(
                    title: String(format: String(localized: "%@…"), tag.name),
                    action: #selector(Coordinator.delete(_:)),
                    keyEquivalent: ""
                )
                item.target = context.coordinator
                item.representedObject = tag
                submenu.addItem(item)
            }
            deleteItem.submenu = submenu
            menu.addItem(deleteItem)
        }
        button.menu = menu
    }

    @MainActor
    final class Coordinator: NSObject {
        var onToggle: (ConnectionTag) -> Void = { _ in }
        var onNewTag: () -> Void = {}
        var onDelete: (ConnectionTag) -> Void = { _ in }

        @objc func delete(_ sender: NSMenuItem) {
            guard let tag = sender.representedObject as? ConnectionTag else { return }
            onDelete(tag)
        }

        @objc func toggle(_ sender: NSMenuItem) {
            guard let tag = sender.representedObject as? ConnectionTag else { return }
            onToggle(tag)
        }

        @objc func newTag(_ sender: NSMenuItem) {
            onNewTag()
        }
    }
}

#Preview {
    struct PreviewWrapper: View {
        @State private var tagIds: [UUID] = []

        var body: some View {
            VStack(spacing: 20) {
                ConnectionTagEditor(tagIds: $tagIds)
                Text("Selected: \(tagIds.count)")
            }
            .padding()
            .frame(width: 400)
        }
    }

    return PreviewWrapper()
}
