//
//  EntraSignInSheet.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProHTTP

enum EntraSignInStep: Equatable {
    case browser(URL?)
    case requestingCode
    case code(String, URL)
}

struct EntraSignInSheet: View {
    @ObservedObject var presenter: EntraSignInPresenter

    var body: some View {
        DialogScaffold(String(localized: "Sign In to Microsoft Entra ID"), lead: lead) {
            switch presenter.step {
            case .browser, .requestingCode:
                ProgressView()
                    .controlSize(.small)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical)
            case .code(let code, _):
                Text(verbatim: code)
                    .font(.largeTitle.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical)
                    .accessibilityLabel(String(localized: "Sign-in code"))
                    .accessibilityValue(code)
                    .accessibilityIdentifier("entra-device-code")
            }
        } auxiliary: {
            switch presenter.step {
            case .browser:
                Button(String(localized: "Use a Code Instead")) { presenter.useCode() }
                    .secondaryActionStyle()
                    .accessibilityIdentifier("entra-use-code")
            case .requestingCode:
                EmptyView()
            case .code(let code, _):
                Button(String(localized: "Copy Code")) { ClipboardService.shared.writeText(code) }
                    .secondaryActionStyle()
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(String(localized: "Open Browser"), isEnabled: presenter.page != nil) {
                    presenter.reopenBrowser()
                },
                cancel: DialogAction(String(localized: "Cancel")) { presenter.cancel() }
            )
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
    }

    private var lead: String {
        switch presenter.step {
        case .browser:
            return String(localized: "Finish the sign-in in your browser. This sheet closes when you're done.")
        case .requestingCode:
            return String(localized: "Getting a code from Microsoft…")
        case .code:
            return String(localized: "Open the sign-in page in your browser and enter this code. This sheet closes when you finish.")
        }
    }
}

@MainActor
final class EntraSignInPresenter: ObservableObject {
    @Published private(set) var step: EntraSignInStep = .browser(nil)
    private(set) var wantsCode = false
    private var stopWork: (() -> Void)?
    private var isStopped = false
    private var sheet: NSWindow?

    var page: URL? {
        switch step {
        case .browser(let url): return url
        case .requestingCode: return nil
        case .code(_, let url): return url
        }
    }

    // Cancel, Use a Code Instead and the caller's own cancellation all end the work in progress.
    func untilStopped<Value: Sendable>(_ work: @escaping @Sendable () async throws -> Value) async throws -> Value {
        try Task.checkCancellation()
        isStopped = false
        let task = Task { try await work() }
        stopWork = { task.cancel() }
        defer { stopWork = nil }
        let value = try await withTaskCancellationHandler {
            try await task.value
        } onCancel: {
            task.cancel()
        }
        // Work that finished as it was stopped still returns its answer, which nobody wants any more.
        guard !isStopped else { throw CancellationError() }
        try Task.checkCancellation()
        return value
    }

    func openBrowser(_ url: URL) -> Bool {
        step = .browser(url)
        return WebPageOpener.open(url, scope: .https)
    }

    func reopenBrowser() {
        guard let page else { return }
        WebPageOpener.open(page, scope: .https)
    }

    func useCode() {
        wantsCode = true
        step = .requestingCode
        stop()
    }

    func showCode(_ code: String, url: URL) {
        step = .code(code, url)
    }

    func cancel() {
        wantsCode = false
        stop()
    }

    private func stop() {
        isStopped = true
        stopWork?()
    }

    func show(parent: NSWindow?) {
        guard sheet == nil else { return }
        let host = NSHostingController(rootView: EntraSignInSheet(presenter: self))
        host.sizingOptions = .preferredContentSize
        let window = NSWindow(contentViewController: host)
        window.styleMask = [.titled]
        window.title = String(localized: "Sign In to Microsoft Entra ID")
        window.isReleasedWhenClosed = false
        sheet = window
        if let parent = AlertHelper.resolveWindow(parent) {
            parent.beginSheet(window)
        } else {
            window.center()
            window.makeKeyAndOrderFront(nil)
        }
    }

    func close() {
        guard let sheet else { return }
        self.sheet = nil
        if let parent = sheet.sheetParent {
            parent.endSheet(sheet)
        } else {
            sheet.orderOut(nil)
        }
    }
}
