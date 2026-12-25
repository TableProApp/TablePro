//
//  AlertHelper+Consent.swift
//  TablePro
//

import AppKit

internal struct ConsentCode: Equatable, Sendable {
    internal let caption: String?
    internal let code: String
}

internal enum ConsentAnswer: Sendable, Equatable {
    case approved
    case declined
    case unanswered
}

extension AlertHelper {
    // An MCP client or a script may wait on a Mac nobody is at, so the prompt withdraws itself.
    static let consentAnswerWindow: TimeInterval = 60

    // An approval: Escape cancels and Return does nothing, so running code takes a deliberate click. Code and other text
    // that arrived with the connection goes into a revealed accessory, never the message.
    static func askConsent(
        title: String,
        message: String,
        confirmButton: String,
        code: [ConsentCode] = [],
        window: NSWindow?
    ) async -> ConsentAnswer {
        let kind = AlertKind.approval(allow: confirmButton, decline: String(localized: "Cancel"))
        let alert = makeAlert(AlertContent(title: title, message: message, kind: kind))
        if !code.isEmpty {
            alert.accessoryView = codeAccessory(code, for: alert)
        }
        let response = await response(to: alert, in: window, answerWithin: consentAnswerWindow)
        if response == .abort { return .unanswered }
        return result(of: alert, kind: kind, response: response).answer == 0 ? .approved : .declined
    }

    // Everything one connect asks for, with one answer. Only Allow and Connect approves: Escape, closing the sheet and
    // running out of time approve nothing. Each item gets the time its own alert would, so four are not read in one's.
    static func runConnectConsent(_ request: ConnectConsentRequest) async -> ConsentAnswer {
        let gate = ModalDecisionGate<ConsentAnswer>(cancellationOutcome: .success(.declined))
        let limit = consentAnswerWindow * Double(request.kinds.count)
        let withdrawal = Task {
            try? await Task.sleep(for: .seconds(limit))
            guard !Task.isCancelled else { return }
            gate.deliver(.success(.unanswered))
        }
        defer { withdrawal.cancel() }
        let answer = try? await runHostedDecision(
            title: ConnectConsentPrompt.title(for: request),
            fittingWidth: ConnectConsentSheet.width,
            gate: gate,
            window: nil,
            rootView: ConnectConsentSheet(request: request) { allowed in
                gate.deliver(.success(allowed ? .approved : .declined))
            }
        )
        return answer ?? .declined
    }

    // `informativeText` neither scrolls nor reveals invisible characters, so line breaks or a bidi override could hide
    // part of the code being approved.
    static func codeAccessory(_ sections: [ConsentCode], for alert: NSAlert) -> NSView {
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        for section in sections {
            if let caption = section.caption {
                let label = NSTextField(labelWithString: caption)
                label.font = .systemFont(ofSize: NSFont.smallSystemFontSize, weight: .semibold)
                stack.addArrangedSubview(label)
            }
            let box = revealedTextAccessory(section.code, for: alert, visibleLines: sections.count > 1 ? 5 : 8)
            box.translatesAutoresizingMaskIntoConstraints = false
            NSLayoutConstraint.activate([
                box.widthAnchor.constraint(equalToConstant: box.frame.width),
                box.heightAnchor.constraint(equalToConstant: box.frame.height),
            ])
            stack.addArrangedSubview(box)
            if section.caption != nil, section != sections.last {
                stack.setCustomSpacing(12, after: box)
            }
        }
        stack.frame = NSRect(origin: .zero, size: stack.fittingSize)
        return stack
    }

    // A repeating run loop timer withdraws it: no main-actor task runs under runModal, and a queued sheet has no parent yet.
    static func response(
        to alert: NSAlert,
        in window: NSWindow?,
        answerWithin limit: TimeInterval
    ) async -> NSApplication.ModalResponse {
        let timer = Timer(fire: Date.now.addingTimeInterval(limit), interval: 0.25, repeats: true) { _ in
            MainActor.assumeIsolated { withdraw(alert) }
        }
        RunLoop.main.add(timer, forMode: .common)
        defer { timer.invalidate() }
        return await response(to: alert, in: window)
    }

    // Ends an alert whose question no longer stands. Its completion still runs, with a response no button gives.
    static func withdraw(_ alert: NSAlert) {
        if let parent = alert.window.sheetParent {
            parent.endSheet(alert.window, returnCode: .abort)
            return
        }
        guard NSApp.modalWindow === alert.window else { return }
        // A stop from outside the modal loop's event handling waits for the next event, so one is posted.
        NSApp.stopModal(withCode: .abort)
        if let wake = NSEvent.otherEvent(
            with: .applicationDefined,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            subtype: 0,
            data1: 0,
            data2: 0
        ) {
            NSApp.postEvent(wake, atStart: true)
        }
    }
}
