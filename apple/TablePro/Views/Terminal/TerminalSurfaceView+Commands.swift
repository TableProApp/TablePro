import AppKit
import TableProFFI

// The Edit menu and the context menu: Copy, Paste, Select All, Clear to Start and Find reach the terminal as they reach
// any text view.
extension TerminalSurfaceView: NSMenuItemValidation {
    @objc func copy(_ sender: Any?) {
        guard let text = session.core.selectionText(), !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc func paste(_ sender: Any?) {
        guard session.isRunning, let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        do {
            try session.core.paste(text: text, allowUnsafe: false)
        } catch CoreError.Failed(let info) where info.code == "terminal.paste_unsafe" {
            confirmUnsafePaste(text)
        } catch {
            NSSound.beep()
        }
    }

    @objc override func selectAll(_ sender: Any?) {
        _ = try? session.core.selectAll()
        requestFrame()
        NSAccessibility.post(element: self, notification: .selectedTextChanged)
    }

    @objc func clearTerminal(_ sender: Any?) {
        session.core.clear()
        requestFrame()
    }

    @objc func performFind(_ sender: Any?) {
        onFind?()
    }

    @objc func openTerminalLink(_ sender: NSMenuItem) {
        guard let uri = sender.representedObject as? String else { return }
        TerminalLinks.open(uri)
    }

    @objc func copyTerminalLink(_ sender: NSMenuItem) {
        guard let uri = sender.representedObject as? String else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(uri, forType: .string)
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(copy(_:)):
            return session.core.hasSelection()
        case #selector(paste(_:)):
            return session.isRunning && NSPasteboard.general.string(forType: .string) != nil
        case #selector(clearTerminal(_:)):
            return !isAlternateScreen
        case #selector(openTerminalLink(_:)):
            return (item.representedObject as? String).flatMap(TerminalLinks.openableURL) != nil
        default:
            return true
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = NSMenu()
        if let uri = link(at: convert(event.locationInWindow, from: nil)) {
            let open = NSMenuItem(title: String(localized: "Open Link"), action: #selector(openTerminalLink(_:)), keyEquivalent: "")
            open.representedObject = uri
            open.target = self
            let copyLink = NSMenuItem(title: String(localized: "Copy Link"), action: #selector(copyTerminalLink(_:)), keyEquivalent: "")
            copyLink.representedObject = uri
            copyLink.target = self
            menu.addItem(open)
            menu.addItem(copyLink)
            menu.addItem(.separator())
        }
        for (title, action) in [
            (String(localized: "Copy"), #selector(copy(_:))),
            (String(localized: "Paste"), #selector(paste(_:))),
            (String(localized: "Select All"), #selector(selectAll(_:))),
        ] {
            let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
            item.target = self
            menu.addItem(item)
        }
        menu.addItem(.separator())
        let clear = NSMenuItem(title: String(localized: "Clear to Start"), action: #selector(clearTerminal(_:)), keyEquivalent: "")
        clear.target = self
        menu.addItem(clear)
        let find = NSMenuItem(title: String(localized: "Find…"), action: #selector(performFind(_:)), keyEquivalent: "")
        find.target = self
        menu.addItem(find)
        return menu
    }

    // Bracketed paste is off and the text holds a line break or a control character: the program would run it as typed.
    private func confirmUnsafePaste(_ text: String) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = String(localized: "Paste Text That Can Run Commands?")
        alert.informativeText = String(
            localized: "The text holds a line break or a control character, so the program may run it as soon as it arrives."
        )
        alert.addButton(withTitle: String(localized: "Paste"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        guard let window else { return }
        alert.beginSheetModal(for: window) { [weak self] response in
            MainActor.assumeIsolated {
                guard response == .alertFirstButtonReturn, let self, self.session.isRunning else { return }
                try? self.session.core.paste(text: text, allowUnsafe: true)
            }
        }
    }
}
