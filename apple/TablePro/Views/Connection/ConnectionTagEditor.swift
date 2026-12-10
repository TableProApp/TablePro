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

    // Toggles draw the checkmark themselves; a label built from a stack was flattened to its title.
    private var tagMenu: some View {
        Menu {
            ForEach(allTags) { tag in
                Toggle(isOn: Binding(
                    get: { tagIds.contains(tag.id) },
                    set: { isOn in isOn ? toggleOn(tag.id) : toggleOff(tag.id) }
                )) {
                    Label {
                        Text(verbatim: tag.name)
                    } icon: {
                        if let image = ConnectionLibrarySymbols.tagImage(for: tag.color) {
                            Image(nsImage: image)
                        }
                    }
                }
            }

            Divider()

            // Typing a name in the field creates the tag, so New Tag only puts the cursor there.
            Button(String(localized: "New Tag…")) {
                focusRequest += 1
            }
        } label: {
            Image(systemName: "tag")
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.visible)
        .fixedSize()
        .help(Text("Choose Tags"))
        // An icon-only pull-down publishes no name of its own.
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text("Choose Tags"))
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
                title: String(format: String(localized: "Rename Tag “%@”"), name),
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
