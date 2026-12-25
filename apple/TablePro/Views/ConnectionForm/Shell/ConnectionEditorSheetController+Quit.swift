//
//  ConnectionEditorSheetController+Quit.swift
//  TablePro
//

import AppKit

extension ConnectionEditorSheetController {
    // Asked before anything else a quit stops, so Cancel here leaves the app as it was. Team edits on their way are
    // waited for first; then one editor asks with its own sheet, and two or more ask one Review Changes question before
    // each asks. The person can work in any window while a question is up, so every round reads the editors afresh: one
    // closed meanwhile is never shown again, one edited meanwhile is asked too, and a team edit saved meanwhile counts.
    // An editor still at its engine step holds nothing to save.
    static func prepareToTerminate(
        _ editors: @MainActor () -> [ConnectionEditorSheetController] = { openEditorsFrontToBack },
        publishes: TeamCopyPublishes = .shared,
        review: @MainActor (_ count: Int, _ front: ConnectionEditorSheetController) async -> WindowCloseReview.Answer
            = { count, front in
                front.bringForward()
                return await WindowCloseReview.askBeforeQuitting(windowCount: count, anchor: front.window)
            },
        ask: @MainActor (ConnectionEditorSheetController, ConnectionEditorSavePrompt) async -> ConnectionEditorCloseGuard.Choice
            = { await $0.askToSaveBeforeQuitting($1) }
    ) async -> Bool {
        let unsettledBefore = publishes.unsettledCount
        var reviewing = false
        var discarded: [ObjectIdentifier: ConnectionDraft] = [:]
        while true {
            let open = editors().filter { editor in
                guard let store = editor.store else { return false }
                return !store.isClosing
            }
            // Taken before the first wait, so a publish that ends while another is awaited is still read.
            let inFlight = publishes.inFlight
            if !inFlight.isEmpty {
                for publish in inFlight {
                    guard await publish.value.letsQuitGoOn else { return false }
                }
                continue
            }
            guard publishes.unsettledCount == unsettledBefore else { return false }
            // A sheet already up is a question the person is answering; the quit never asks over it. A changed profile
            // is work the editor's own question doesn't cover, so it is saved or dropped first.
            if let busy = open.first(where: { $0.window?.attachedSheet != nil || $0.hasProfileChanges }) {
                busy.bringForward()
                NSSound.beep()
                return false
            }
            let unsaved = open.filter { editor in
                editor.holdsChangesToReview && discarded[ObjectIdentifier(editor)] != editor.store?.draft
            }
            guard let next = unsaved.first, case .askToSave(let prompt) = next.closeVerdict else { return true }
            if unsaved.count > 1, !reviewing {
                switch await review(unsaved.count, next) {
                case .review:
                    reviewing = true
                    continue
                case .discard:
                    // On through the next round, which still waits for a team edit saved while the question was up.
                    for editor in unsaved {
                        discarded[ObjectIdentifier(editor)] = editor.store?.draft
                    }
                    continue
                case .cancel:
                    return false
                }
            }
            switch await next.answerTermination(prompt, ask: ask) {
            case .saved:
                continue
            case .discarded:
                discarded[ObjectIdentifier(next)] = next.store?.draft
            case .stopped:
                return false
            }
        }
    }

    // The quit never asks the editors' close question, so each ends here to reap what a running test staged.
    // A sign-in that ended takes its team's copies with it, and the secrets they show, unsaved edits included.
    static func closeTeamCopyEditors() {
        for (request, controller) in controllers {
            guard case .editTeamCopy = request else { continue }
            controller.end()
        }
    }

    static func closeAllForTermination() {
        for controller in Array(controllers.values) {
            controller.end()
        }
    }

    // In the order of the windows they hang on.
    static var openEditorsFrontToBack: [ConnectionEditorSheetController] {
        let order = NSApp.orderedWindows
        return controllers.values.sorted { lhs, rhs in
            let left = lhs.host.flatMap { order.firstIndex(of: $0) } ?? order.count
            let right = rhs.host.flatMap { order.firstIndex(of: $0) } ?? order.count
            return left < right
        }
    }

    // MARK: - Closing

    var closeVerdict: ConnectionEditorCloseGuard.Verdict {
        form?.closeVerdict ?? .close
    }

    func requestClose() {
        if step == .profile {
            goBackFromProfile()
        } else if let form {
            form.requestClose()
        } else {
            end()
        }
    }

    func resolveClose(_ choice: ConnectionEditorCloseGuard.Choice) {
        form?.resolveClose(choice)
    }

    func consumesKeyDown(_ event: NSEvent) -> Bool {
        form?.consumesKeyDown(event) ?? false
    }

    private var holdsChangesToReview: Bool {
        _ = form?.endEditing()
        if case .askToSave = closeVerdict { return true }
        return false
    }

    private enum TerminationAnswer {
        case saved
        case discarded
        case stopped
    }

    // Save never connects here: the app is about to quit. A team edit's Save is still on its way when this returns, so
    // the next round waits for the team's answer. A Save that fails keeps the editor and stops the quit.
    private func answerTermination(
        _ prompt: ConnectionEditorSavePrompt,
        ask: @MainActor (ConnectionEditorSheetController, ConnectionEditorSavePrompt) async -> ConnectionEditorCloseGuard.Choice
    ) async -> TerminationAnswer {
        guard let store else { return .discarded }
        switch await ask(self, prompt) {
        case .save:
            switch store.save(connect: false) {
            case .success, .failure(.teamPublishInFlight):
                return .saved
            case .failure:
                return .stopped
            }
        case .dontSave:
            return .discarded
        case .cancel:
            form?.revealWhatBlocksSave()
            return .stopped
        }
    }

    // The question Cancel asks, on the editor sheet, so a quit asks what closing it asks.
    func askToSaveBeforeQuitting(_ prompt: ConnectionEditorSavePrompt) async -> ConnectionEditorCloseGuard.Choice {
        // A quit can come from outside the app, and a background process has no Dock icon to reach the sheet by.
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        bringForward()
        let response = await AlertHelper.response(to: ConnectionEditorCloseGuard.makeAlert(prompt), in: window)
        return ConnectionEditorCloseGuard.choice(for: response, canSave: prompt.canSave)
    }
}
