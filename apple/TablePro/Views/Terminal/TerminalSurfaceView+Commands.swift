import AppKit
import TableProFFI

// The Edit menu and the context menu: Copy, Paste, Select All, Clear to Start and Find reach the terminal as they reach
// any text view, and the prompt commands reach it while the shell marks its prompts.
extension TerminalSurfaceView: NSMenuItemValidation {
    @objc func copy(_ sender: Any?) {
        guard let text = session.core.selectionText(), !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc func paste(_ sender: Any?) {
        guard session.isRunning, let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        returnToPrompt()
        do {
            try session.core.paste(text: text, allowUnsafe: false)
        } catch CoreError.Failed(let info) where info.code == "terminal.paste_unsafe" {
            confirmUnsafePaste(text)
        } catch {
            presentPasteRefusal(error)
        }
    }

    // Nothing of a refused paste reached the program, so the alert says why and what to do instead.
    func presentPasteRefusal(_ error: Error) {
        guard case CoreError.Failed(let info) = error else {
            NSSound.beep()
            return
        }
        switch info.code {
        case "terminal.paste_too_large":
            AlertHelper.showError(
                title: String(localized: "Couldn't Paste the Text"),
                message: String(localized: "A terminal takes at most 4 MB in one paste. Save the text to a file and have the program read it."),
                window: window
            )
        case "terminal.input_full":
            AlertHelper.showError(
                title: String(localized: "Couldn't Paste the Text"),
                message: String(localized: "The program isn't reading its input. Paste again once it has read what it was given."),
                window: window
            )
        default:
            NSSound.beep()
        }
    }

    @objc override func selectAll(_ sender: Any?) {
        _ = try? session.core.selectAll()
        selectionChangePending = true
        requestFrame()
    }

    @objc func clearTerminal(_ sender: Any?) {
        session.core.clear()
        requestFrame()
    }

    @objc func performFind(_ sender: Any?) {
        onFind?()
    }

    @objc func selectTerminalCommandOutput(_ sender: Any?) {
        session.selectLastCommandOutput()
        selectionChangePending = true
        requestFrame()
    }

    @objc func jumpToPreviousTerminalPrompt(_ sender: Any?) {
        session.jumpToPrompt(by: -1)
        requestFrame()
    }

    @objc func jumpToNextTerminalPrompt(_ sender: Any?) {
        session.jumpToPrompt(by: 1)
        requestFrame()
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
        case #selector(selectTerminalCommandOutput(_:)),
             #selector(jumpToPreviousTerminalPrompt(_:)),
             #selector(jumpToNextTerminalPrompt(_:)):
            return session.hasPromptMarks
        case #selector(openTerminalLink(_:)):
            return (item.representedObject as? String).flatMap(TerminalLinks.openableURL) != nil
        default:
            return true
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = NSMenu()
        if let uri = link(at: convert(event.locationInWindow, from: nil)) {
            if TerminalLinks.openableURL(uri) != nil {
                let open = NSMenuItem(title: String(localized: "Open Link"), action: #selector(openTerminalLink(_:)), keyEquivalent: "")
                open.representedObject = uri
                open.target = self
                menu.addItem(open)
            }
            let copyLink = NSMenuItem(title: String(localized: "Copy Link"), action: #selector(copyTerminalLink(_:)), keyEquivalent: "")
            copyLink.representedObject = uri
            copyLink.target = self
            menu.addItem(copyLink)
            menu.addItem(.separator())
        }
        var items = [
            (String(localized: "Copy"), #selector(copy(_:))),
            (String(localized: "Paste"), #selector(paste(_:))),
            (String(localized: "Select All"), #selector(selectAll(_:))),
        ]
        // Hidden rather than dimmed without prompt marks, as a context menu leaves out what cannot apply.
        if session.hasPromptMarks {
            items.append((ShortcutAction.selectTerminalCommandOutput.command.title, #selector(selectTerminalCommandOutput(_:))))
        }
        for (title, action) in items {
            let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
            item.target = self
            menu.addItem(item)
        }
        menu.addItem(.separator())
        if !isAlternateScreen {
            let clear = NSMenuItem(title: String(localized: "Clear to Start"), action: #selector(clearTerminal(_:)), keyEquivalent: "")
            clear.target = self
            menu.addItem(clear)
        }
        let find = NSMenuItem(title: String(localized: "Find…"), action: #selector(performFind(_:)), keyEquivalent: "")
        find.target = self
        menu.addItem(find)
        return menu
    }

    // Bracketed paste is off and the text holds a line break or a control character: the program would run it as typed.
    private func confirmUnsafePaste(_ text: String) {
        let content = AlertContent(
            title: String(localized: "Paste Text That Can Run Commands?"),
            message: String(
                localized: "The text holds a line break or a control character, so the program may run it as soon as it arrives."
            ),
            kind: .command(String(localized: "Paste"))
        )
        Task { [weak self] in
            let result = await AlertHelper.ask(content, in: self?.window)
            guard result.answer == 0, let self, self.session.isRunning else { return }
            self.returnToPrompt()
            do {
                try self.session.core.paste(text: text, allowUnsafe: true)
            } catch {
                self.presentPasteRefusal(error)
            }
        }
    }
}
