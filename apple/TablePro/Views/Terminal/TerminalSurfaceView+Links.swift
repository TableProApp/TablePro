import AppKit
import TableProFFI
import TableProHTTP

// What a link a program prints may open: a web page over HTTPS, or one this Mac serves. Anything else, a file, a share
// or an app's own scheme, could run something the user did not mean to, so it is only offered as Copy Link.
enum TerminalLinks {
    static func openableURL(_ uri: String) -> URL? {
        WebPageOpener.page(uri, scope: .httpsOrLoopbackHTTP)
    }

    @MainActor
    @discardableResult
    static func open(_ uri: String) -> Bool {
        guard let url = openableURL(uri) else { return false }
        return WebPageOpener.open(url, scope: .httpsOrLoopbackHTTP)
    }
}

extension TerminalSurfaceView {
    // The OSC 8 link under a point, from the frame the view shows.
    func link(at point: CGPoint) -> String? {
        guard let frame = lastFrame, frame.linkIDCount > 0 else { return nil }
        let cell = cell(at: point)
        let id = frame.linkID(x: cell.x, y: cell.y)
        return id == 0 ? nil : frame.linkURI(id)
    }

    func updateLinkCursor(for event: NSEvent? = nil) {
        guard let window else { return }
        let location = event?.locationInWindow ?? window.mouseLocationOutsideOfEventStream
        let point = convert(location, from: nil)
        guard bounds.contains(point) else { return }
        let commandHeld = (event?.modifierFlags ?? NSEvent.modifierFlags).contains(.command)
        let overLink = commandHeld && link(at: point) != nil
        (overLink ? NSCursor.pointingHand : NSCursor.iBeam).set()
    }

    // Command-click opens a link the frame names, when its scheme is one a click may open.
    func openLink(at event: NSEvent) -> Bool {
        guard event.modifierFlags.contains(.command), let uri = link(at: convert(event.locationInWindow, from: nil)) else {
            return false
        }
        if !TerminalLinks.open(uri) {
            NSSound.beep()
        }
        return true
    }
}
