import Foundation
@testable import TablePro
import Testing

struct TerminalLinkTests {
    @Test("A web page over HTTPS, or one this Mac serves, opens on Command-click")
    func openable() {
        #expect(TerminalLinks.openableURL("https://tablepro.app/docs")?.host == "tablepro.app")
        #expect(TerminalLinks.openableURL("http://localhost:8080") != nil)
        #expect(TerminalLinks.openableURL("http://127.0.0.1:3000/health") != nil)
    }

    @Test("A file, plain HTTP to another host, mail, an app's scheme or a script never opens, only Copy Link offers it")
    func notOpenable() {
        #expect(TerminalLinks.openableURL("file:///etc/passwd") == nil)
        #expect(TerminalLinks.openableURL("http://example.com") == nil)
        #expect(TerminalLinks.openableURL("mailto:tp@example.com") == nil)
        #expect(TerminalLinks.openableURL("smb://server/share") == nil)
        #expect(TerminalLinks.openableURL("x-apple.systempreferences:com.apple.preference") == nil)
        #expect(TerminalLinks.openableURL("javascript:alert(1)") == nil)
        #expect(TerminalLinks.openableURL("not a url") == nil)
    }
}
