//
//  EntraDeviceCodeSheet.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProHTTP

// Microsoft's page asks for a code typed in; the sheet shows it until the sign-in finishes and writes the clipboard
// only when Copy Code is clicked.
struct EntraDeviceCodeSheet: View {
    let code: String
    let onCopy: () -> Void
    let onOpenBrowser: () -> Void
    let onCancel: () -> Void

    var body: some View {
        DialogScaffold(
            String(localized: "Sign In to Microsoft Entra ID"),
            lead: String(localized: "Open the sign-in page in your browser and enter this code. This sheet closes when you finish.")
        ) {
            Text(verbatim: code)
                .font(.largeTitle.monospaced())
                .textSelection(.enabled)
                .frame(maxWidth: .infinity)
                .padding(.vertical)
                .accessibilityLabel(String(localized: "Sign-in code"))
                .accessibilityValue(code)
                .accessibilityIdentifier("entra-device-code")
        } auxiliary: {
            Button(String(localized: "Copy Code"), action: onCopy)
                .secondaryActionStyle()
        } actions: {
            DialogButtons(
                primary: DialogAction(String(localized: "Open Browser")) { onOpenBrowser() },
                cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
            )
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
    }
}

@MainActor
final class EntraDeviceCodePresenter {
    private var sheet: NSWindow?
    var onCancel: (() -> Void)?

    func show(url: URL, code: String, parent: NSWindow?) {
        guard sheet == nil else { return }
        let view = EntraDeviceCodeSheet(
            code: code,
            onCopy: { ClipboardService.shared.writeText(code) },
            onOpenBrowser: { WebPageOpener.open(url, scope: .https) },
            onCancel: { [weak self] in self?.onCancel?() }
        )
        let host = NSHostingController(rootView: view)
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
