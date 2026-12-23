//
//  ConnectionEditorStore+URL.swift
//  TablePro
//

import Combine
import Foundation
import TableProConnectionLibrary

struct PastedURLNotice: Equatable, Identifiable {
    let id = UUID()
    let changes: [String]
    var sourceText = ""

    var message: String {
        guard !changes.isEmpty else { return String(localized: "The URL matches this connection.") }
        let list = changes.formatted(.list(type: .and))
        return String(format: String(localized: "Filled from the URL: %@."), list)
    }
}

enum PastedURLOutcome: Equatable {
    case notAURL
    case applied(PastedURLNotice)
    case needsRetypeConfirmation(RetypeProposal)
}

extension ConnectionEditorStore {
    static let pasteActionName = String(localized: "Paste Connection URL")

    // Only one change that turns text without a scheme into a whole URL counts; typing never gets there in one step.
    static func pastedURL(replacing old: String, with new: String) -> String? {
        let trimmed = new.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !old.contains("://"), trimmed.contains("://"), new.count - old.count > 1 else { return nil }
        guard case .success = ConnectionURLParser.parse(trimmed) else { return nil }
        return trimmed
    }

    func setHost(_ text: String, undoManager: UndoManager?) {
        let restoring = undoManager?.isUndoing == true || undoManager?.isRedoing == true
        if !restoring, let url = Self.pastedURL(replacing: draft.host, with: text) {
            // The field still shows the pasted URL and hands it back; applying it again would find nothing changed.
            if pastedURLNotice?.sourceText == url || pendingPastedURL != nil {
                objectWillChange.send()
                return
            }
            if case .notAURL = applyPastedURL(url, undoManager: undoManager) {
                update { $0.host = text }
            }
            return
        }
        update { $0.host = text }
    }

    // What Undo of a paste puts back. A secret's value comes back with how the form got it, so a read one is checked
    // again and a field the store cleared stays marked.
    struct EditState {
        let draft: ConnectionDraft
        let clearedSecrets: Set<SecretWritePlan.Item>
        let secretReadings: [SecretWritePlan.Item: SecretReading]
    }

    func captureEditState() -> EditState {
        EditState(draft: draft, clearedSecrets: context.clearedSecrets, secretReadings: secretReadings)
    }

    // Import from URL's mapping; a saved connection is never renamed, downgraded or given raw options, and a retype asks.
    @discardableResult
    func applyPastedURL(_ text: String, undoManager: UndoManager?) -> PastedURLOutcome {
        if let undoManager {
            self.undoManager = undoManager
        }
        guard case .success(let parsed) = ConnectionURLParser.parse(text.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            return .notAURL
        }
        return applyParsedURL(parsed, sourceText: text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    // A URL the engine step already parsed, through the same mapping as a paste into Host.
    @discardableResult
    func applyParsedURL(_ parsed: ParsedConnectionURL, sourceText: String = "") -> PastedURLOutcome {
        if parsed.type != draft.type {
            let proposal = proposeRetype(to: parsed.type)
            if !isNew, proposal.needsConfirmation {
                pendingPastedURL = parsed
                pendingRetype = proposal
                return .needsRetypeConfirmation(proposal)
            }
            return .applied(applyPasted(parsed, retypeTo: parsed.type, sourceText: sourceText))
        }
        return .applied(applyPasted(parsed, retypeTo: nil, sourceText: sourceText))
    }

    @discardableResult
    func applyPasted(_ parsed: ParsedConnectionURL, retypeTo type: DatabaseType?, sourceText: String = "") -> PastedURLNotice {
        let before = captureEditState()
        isApplyingPaste = true
        defer { isApplyingPaste = false }
        if let type {
            retype(to: type)
        }
        var next = draft
        next.apply(parsed, traits: traits, policy: isNew ? .newConnection : .existingConnection, safeModeFloor: safeModeFloor)
        commit(next)
        let notice = PastedURLNotice(
            changes: ConnectionDraft.changedValues(from: before.draft, to: draft, traits: traits),
            sourceText: sourceText
        )
        pastedURLSnapshot = before
        pastedURLNotice = notice
        registerPasteUndo(restoring: before)
        return notice
    }

    private func registerPasteUndo(restoring state: EditState) {
        guard let undoManager else { return }
        undoManager.registerUndo(withTarget: self) { store in
            MainActor.assumeIsolated { store.restore(state) }
        }
        undoManager.setActionName(Self.pasteActionName)
    }

    // Restores the whole draft, password and type included, and registers the way back. No edit: a value it brings
    // back keeps the reading or the cleared mark it had.
    func restore(_ state: EditState) {
        let current = captureEditState()
        if state.draft.type != traits.type {
            cancelTest()
            traits = ConnectionTypeTraits.live(for: state.draft.type, pluginManager: services.pluginManager)
        }
        draft = ConnectionEditorEngine.normalized(state.draft, traits, context)
        secretReadings = state.secretReadings
        context.clearedSecrets = state.clearedSecrets
        refreshDerivedState()
        dismissPastedURLNotice()
        registerPasteUndo(restoring: current)
        // A read the library moved away from since the state was taken reads as missing, as one never undone.
        clearSecretsReadingAsMissing()
    }

    // The notice's Undo button: the state before the paste, whatever the undo stack holds above it.
    func undoPastedURL() {
        guard let before = pastedURLSnapshot else { return }
        undoManager?.removeAllActions(withTarget: self)
        restore(before)
    }

    func dismissPastedURLNotice() {
        pastedURLNotice = nil
        pastedURLSnapshot = nil
    }

    // MARK: - Copy as URL

    var canCopyURL: Bool {
        ConnectionURLFormatter.canFormat(testRecord(testId: connectionId))
    }

    // Built from the stripped edits, with no password of either kind.
    func connectionURLForCopy() -> String {
        var record = testRecord(testId: connectionId)
        let secretIds = ConnectionEditorEngine.secretFieldIds(traits, originalTraits: originalTraits)
        record.additionalFields = ConnectionSecretOptions.removingSecrets(from: record.additionalFields)
            .filter { !secretIds.contains($0.key) }
        return ConnectionURLFormatter.format(record, password: nil, sshPassword: nil, sshProfile: selectedSSHProfile)
    }
}
