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

    // Escape cancels and Return does nothing, so approving running code takes a deliberate click.
    static func askConsent(
        title: String,
        message: String,
        confirmButton: String,
        code: [ConsentCode] = [],
        window: NSWindow?
    ) async -> ConsentAnswer {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .warning
        if !code.isEmpty {
            alert.accessoryView = codeAccessory(code)
        }
        addConfirmAndCancel(to: alert, confirmButton: confirmButton, cancelButton: String(localized: "Cancel"))
        switch await response(to: alert, in: window, answerWithin: consentAnswerWindow) {
        case .alertFirstButtonReturn:
            return .approved
        case .abort:
            return .unanswered
        default:
            return .declined
        }
    }

    // `informativeText` neither scrolls nor reveals invisible characters, so line breaks or a bidi override could hide
    // part of the code being approved. An overlay scroller stays hidden until scrolled; a legacy one shows on any overflow.
    static func codeAccessory(_ sections: [ConsentCode]) -> NSView {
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
            let box = scrollingTextAccessory(RevealedText(section.code).plainText)
            box.scrollerStyle = .legacy
            box.autohidesScrollers = true
            box.translatesAutoresizingMaskIntoConstraints = false
            NSLayoutConstraint.activate([
                box.widthAnchor.constraint(equalToConstant: box.frame.width),
                box.heightAnchor.constraint(equalToConstant: sections.count > 1 ? 96 : box.frame.height),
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

    private static func withdraw(_ alert: NSAlert) {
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
