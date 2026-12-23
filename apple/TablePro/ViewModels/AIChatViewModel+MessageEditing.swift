//
//  AIChatViewModel+MessageEditing.swift
//  TablePro
//

import Foundation

struct ChatMessageEdit {
    // What the composer held before the edit took it over.
    struct Draft {
        let text: String
        let context: [ContextItem]
        let images: [ChatImageInput]
    }

    let messageID: UUID
    let draft: Draft
}

extension AIChatViewModel {
    func editMessage(_ message: ChatTurn) {
        guard message.role == .user, !isStreaming else { return }
        guard messages.contains(where: { $0.id == message.id }) else { return }

        if let messageEdit {
            attachedImages.forEach(deleteDraftFile(of:))
            self.messageEdit = ChatMessageEdit(messageID: message.id, draft: messageEdit.draft)
        } else {
            messageEdit = ChatMessageEdit(
                messageID: message.id,
                draft: ChatMessageEdit.Draft(text: inputText, context: attachedContext, images: attachedImages)
            )
        }
        inputText = message.plainText
        attachedContext = message.blocks.compactMap { block in
            guard case .attachment(let item) = block.kind else { return nil }
            if case .queryContext = item { return nil }
            return item
        }
        attachedImages = message.blocks.compactMap { block in
            guard case .image(let input) = block.kind else { return nil }
            return input
        }
        imagesFromTranscript.formUnion(attachedImages.compactMap(\.cacheFilename))
        composerDraft.focusRequest &+= 1
    }

    // The conversation stays as it was, and what was being written before the edit comes back.
    func cancelMessageEdit() {
        guard let messageEdit else { return }
        self.messageEdit = nil
        restore(messageEdit.draft)
    }

    // Sending is what replaces the message and the replies after it. Called once the new turn has left the composer.
    func applyMessageEdit() {
        guard let messageEdit else { return }
        self.messageEdit = nil
        if let index = messages.firstIndex(where: { $0.id == messageEdit.messageID }) {
            messages.removeSubrange(index...)
        }
        restore(messageEdit.draft)
    }

    // Whether the edit under way replaces this message or a reply after it.
    func isReplacedByEdit(_ message: ChatTurn) -> Bool {
        guard let messageEdit,
              let edited = messages.firstIndex(where: { $0.id == messageEdit.messageID }),
              let index = messages.firstIndex(where: { $0.id == message.id })
        else { return false }
        return index > edited
    }

    private func restore(_ draft: ChatMessageEdit.Draft) {
        attachedImages.forEach(deleteDraftFile(of:))
        inputText = draft.text
        attachedContext = draft.context
        attachedImages = draft.images
    }

    func resolveTurnForWire(_ turn: ChatTurn) async -> ChatTurnWire {
        await materializeQueryContexts(in: turn)
        let snapshot = turn.wireSnapshot
        let attachments = snapshot.blocks.compactMap { block -> ContextItem? in
            if case .attachment(let item) = block.kind { return item }
            return nil
        }
        guard !attachments.isEmpty else { return snapshot }

        for item in attachments {
            await primeAttachmentData(for: item)
        }

        let typed = snapshot.blocks.compactMap { block -> String? in
            if case .text(let value) = block.kind { return value }
            return nil
        }.joined()

        let resolved = attachments
            .compactMap { resolveAttachment($0) }
            .joined(separator: "\n\n")
        if resolved.isEmpty { return snapshot }

        let combined = typed.isEmpty ? resolved : typed + "\n\n---\n\n" + resolved
        let others = snapshot.blocks.filter { block in
            switch block.kind {
            case .text, .attachment: return false
            case .image, .toolUse, .toolResult, .reasoning, .sqlWalkthrough: return true
            }
        }
        return ChatTurnWire(
            id: snapshot.id,
            role: snapshot.role,
            blocks: [.text(combined)] + others,
            timestamp: snapshot.timestamp,
            usage: snapshot.usage,
            modelId: snapshot.modelId,
            providerId: snapshot.providerId,
            outputLimit: snapshot.outputLimit
        )
    }

    func resolveAttachment(_ item: ContextItem) -> String? {
        switch item {
        case .schema:
            return resolveSchemaAttachment()
        case .table(_, let name):
            return resolveTableAttachment(name: name)
        case .currentQuery(let text):
            let snapshot = text.isEmpty ? (currentQuery ?? "") : text
            guard !snapshot.isEmpty else { return nil }
            return "## Current Query\n" + MarkdownFence.wrap(snapshot)
        case .queryResult(let summary):
            let snapshot = summary.isEmpty ? (queryResults ?? "") : summary
            guard !snapshot.isEmpty else { return nil }
            return "## Query Results\n\(snapshot)"
        case .savedQuery(let id, let name):
            return resolveSavedQueryAttachment(id: id, fallbackName: name)
        case .file:
            return nil
        case .queryContext(let attachment):
            return attachment.rendered
        case .walkthroughStep(let step):
            return step.rendered
        }
    }

    private func resolveSavedQueryAttachment(id: UUID, fallbackName: String) -> String? {
        guard let favorite = cachedSavedQueries[id] else { return nil }
        let displayName = favorite.name.isEmpty ? fallbackName : favorite.name
        let header = displayName.isEmpty
            ? String(localized: "Saved Query")
            : "\(String(localized: "Saved Query")): \(displayName)"
        return "## \(header)\n" + MarkdownFence.wrap(favorite.query, language: "sql")
    }

    private func resolveSchemaAttachment() -> String? {
        guard let section = renderedSchemaSection() else { return nil }
        return "## Schema\n\(section)"
    }

    private func resolveTableAttachment(name: String) -> String? {
        let columns = columnsByTable[CatalogName(name)] ?? []
        guard !columns.isEmpty else { return nil }
        let foreignKeys = foreignKeysByTable[CatalogName(name)] ?? []
        var lines: [String] = ["## Table \(name)"]
        for column in columns {
            lines.append("- \(column.name): \(column.dataType)")
        }
        if !foreignKeys.isEmpty {
            lines.append("Foreign keys:")
            for foreign in foreignKeys {
                lines.append("- \(foreign.column) -> \(foreign.referencedTable).\(foreign.referencedColumn)")
            }
        }
        return lines.joined(separator: "\n")
    }
}
