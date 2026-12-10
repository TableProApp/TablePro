import AppKit

extension NSTableView {
    // NSTableView moves the selection itself but passes Return and Delete up as plain key events, so an
    // insertNewline(_:) or deleteBackward(_:) on the table or above it never runs unless they go through here.
    func interpretCommandKey(_ event: NSEvent) -> Bool {
        interpret(event, as: Self.command(for: event.specialKey))
    }

    // It hands Page Up and Page Down to super untouched too, and AppKit answers scrollPageUp(_:) and scrollPageDown(_:)
    // only in a text view. Kept apart from Return and Delete, which stay plain keys in a list that never routed them.
    func interpretPageKey(_ event: NSEvent) -> Bool {
        interpret(event, as: Self.pageCommand(for: event.specialKey))
    }

    private func interpret(_ event: NSEvent, as command: Selector?) -> Bool {
        guard event.modifierFlags.isDisjoint(with: [.command, .shift, .option, .control]),
              let command,
              answersFromHereUp(command) else { return false }
        interpretKeyEvents([event])
        return true
    }

    private static func pageCommand(for key: NSEvent.SpecialKey?) -> Selector? {
        switch key {
        case .pageUp?:
            return #selector(NSResponder.scrollPageUp(_:))
        case .pageDown?:
            return #selector(NSResponder.scrollPageDown(_:))
        default:
            return nil
        }
    }

    private static func command(for key: NSEvent.SpecialKey?) -> Selector? {
        switch key {
        case .carriageReturn?, .newline?, .enter?:
            return #selector(NSResponder.insertNewline(_:))
        case .delete?:
            return #selector(NSResponder.deleteBackward(_:))
        case .deleteForward?:
            return #selector(NSResponder.deleteForward(_:))
        default:
            return nil
        }
    }

    // A key nobody answers keeps travelling up as a key event, so a sheet's default button still gets Return.
    private func answersFromHereUp(_ command: Selector) -> Bool {
        var responder: NSResponder? = self
        while let current = responder {
            if current.responds(to: command) { return true }
            responder = current.nextResponder
        }
        return false
    }
}
