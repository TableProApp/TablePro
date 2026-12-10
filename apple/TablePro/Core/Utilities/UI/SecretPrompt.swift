//
//  SecretPrompt.swift
//  TablePro
//

import AppKit
import Foundation
import os

internal struct SecretPromptField: Equatable, Sendable {
    let caption: String?
    let placeholder: String
    let isSecure: Bool
}

internal struct SecretPromptRequest: Equatable, Sendable {
    let title: String
    let message: String
    let fields: [SecretPromptField]
    // The checkbox macOS's own server prompt offers ("Remember this password in my keychain"); nil hides it.
    var rememberTitle: String?
    var remembersByDefault = false
    var confirmTitle = String(localized: "Connect")
}

internal struct SecretPromptAnswer: Equatable, Sendable {
    let values: [String]
    let remember: Bool
}

// A secret asked for to finish a connect: an alert sheet on the connection window with secure fields (HIG Alerts:
// "you might need to present a secure text field"). The fields fill the alert's own text width.
@MainActor
internal final class SecretPromptAlert {
    let alert: NSAlert
    let fields: [NSTextField]
    let remember: NSButton?
    // Set when the connect gave up, possibly before the prompt showed; a withdrawn prompt never shows.
    private var withdrawn = false

    init(_ request: SecretPromptRequest) {
        alert = AlertHelper.makeAlert(AlertContent(
            title: request.title,
            message: request.message,
            kind: .command(request.confirmTitle),
            style: .informational
        ))
        let width = AlertHelper.accessoryWidth(for: alert)
        var rows: [NSView] = []
        var fields: [NSTextField] = []
        for field in request.fields {
            if let caption = field.caption {
                let label = NSTextField(wrappingLabelWithString: caption)
                label.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
                label.textColor = .secondaryLabelColor
                label.preferredMaxLayoutWidth = width
                rows.append(label)
            }
            let input: NSTextField = field.isSecure ? NSSecureTextField() : NSTextField()
            input.placeholderString = field.placeholder
            input.setAccessibilityLabel(field.caption ?? field.placeholder)
            rows.append(input)
            fields.append(input)
        }
        if let rememberTitle = request.rememberTitle {
            let checkbox = NSButton(checkboxWithTitle: rememberTitle, target: nil, action: nil)
            checkbox.state = request.remembersByDefault ? .on : .off
            rows.append(checkbox)
            remember = checkbox
        } else {
            remember = nil
        }
        self.fields = fields

        let stack = NSStackView(views: rows)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        for row in rows {
            row.widthAnchor.constraint(equalToConstant: width).isActive = true
        }
        stack.layoutSubtreeIfNeeded()
        stack.frame = NSRect(origin: .zero, size: stack.fittingSize)
        alert.accessoryView = stack
        alert.window.initialFirstResponder = fields.first
    }

    var answer: SecretPromptAnswer {
        SecretPromptAnswer(values: fields.map(\.stringValue), remember: remember?.state == .on)
    }

    // On the working window as a sheet, so other windows stay usable while one connection waits (HIG Sheets).
    func ask(in window: NSWindow?) async -> SecretPromptAnswer? {
        guard !withdrawn else { return nil }
        let response = await AlertHelper.response(to: alert, in: window)
        return response == .alertFirstButtonReturn ? answer : nil
    }

    func askModally() -> SecretPromptAnswer? {
        guard !withdrawn else { return nil }
        return alert.runModal() == .alertFirstButtonReturn ? answer : nil
    }

    // A prompt nobody answers before the connect times out goes away as a Cancel.
    func withdraw() {
        withdrawn = true
        if let parent = alert.window.sheetParent {
            parent.endSheet(alert.window, returnCode: .abort)
        } else if NSApp.modalWindow === alert.window {
            NSApp.abortModal()
        }
    }
}

// The SSH worker asks on its own thread and waits there; the question runs in a main-actor task. A synchronous hop
// to the main thread would hold it while the sheet needs its run loop.
internal enum MainActorQuestion {
    internal static func ask<Answer: Sendable>(
        _ question: @escaping @MainActor @Sendable () async -> Answer
    ) -> Answer {
        let box = OSAllocatedUnfairLock<Answer?>(initialState: nil)
        let answered = DispatchSemaphore(value: 0)
        Task { @MainActor in
            let answer = await question()
            box.withLock { $0 = answer }
            answered.signal()
        }
        answered.wait()
        guard let answer = box.withLock({ $0 }) else {
            preconditionFailure("A main-actor question signalled without an answer")
        }
        return answer
    }
}
