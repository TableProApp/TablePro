import XCTest

final class ConnectionEditorIssueJumpUITests: UITestCase {
    func testConnectJumpsToAnIssueOnAnotherPaneAndSaveWithoutConnectingListsTheConnection() throws {
        let name = "Tunnel Flow"
        let app = try launchApp()
        let welcome = welcomeWindow(in: app)
        XCTAssertTrue(welcome.waitToExist(timeout: 10))

        app.typeShortcut(.newConnection)
        let editor = welcome.sheets.firstMatch
        let search = editor.searchFields["database-type-chooser-search"]
        XCTAssertTrue(waitUntilHittable(search, timeout: 10), "New Connection must present the editor sheet at its engine step")
        search.click()
        search.typeText("PostgreSQL")
        let proceed = editor.buttons["Continue"]
        XCTAssertTrue(
            waitForPredicate(timeout: 10) { proceed.exists && proceed.isEnabled },
            "An exact type name must arm Continue"
        )
        proceed.click()

        XCTAssertTrue(
            editor.buttons["connection-form-back"].waitToExist(timeout: 10),
            "Choosing PostgreSQL must move the same sheet on to the form"
        )
        replaceText(in: editor.textFields["connection-form-name"], with: name)

        showPane("Network", in: editor)
        let transport = editor.popUpButtons["connection-form-transport"]
        XCTAssertTrue(waitUntilHittable(transport, timeout: 10), "Network must offer the transport picker")
        transport.click()
        let sshTunnel = transport.menuItems["SSH Tunnel"]
        XCTAssertTrue(sshTunnel.waitToExist(timeout: 5), "PostgreSQL must offer an SSH tunnel")
        sshTunnel.click()
        let sshHost = editor.textFields["connection-form-ssh-host"]
        XCTAssertTrue(sshHost.waitToExist(timeout: 10), "SSH Tunnel must show the SSH server rows")

        showPane("General", in: editor)
        XCTAssertTrue(waitForPredicate(timeout: 10) { !sshHost.exists }, "General must replace the Network rows")

        let connect = editor.buttons["connection-form-save-connect"]
        let issue = editor.descendants(matching: .any)["connection-form-validation"]
        XCTAssertTrue(waitUntilHittable(issue, timeout: 10), "The footer must name the issue that blocks saving")
        XCTAssertTrue(connect.isEnabled, "Connect stays on, so pressing it can lead to the issue")
        connect.click()

        XCTAssertTrue(waitUntilHittable(sshHost, timeout: 10), "Connect must open the pane that holds the issue")
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { self.holdsKeyboardFocus(sshHost) },
            "Connect must put the keyboard in the field to fix"
        )
        sshHost.typeText("bastion.example.com")
        XCTAssertTrue(waitForPredicate(timeout: 10) { !issue.exists }, "A host must clear the issue")

        let more = editor.descendants(matching: .any)["connection-form-more"]
        XCTAssertTrue(waitUntilHittable(more, timeout: 10), "The footer must offer the More menu")
        more.click()
        let saveOnly = app.menuItems["Save Without Connecting"]
        XCTAssertTrue(saveOnly.waitToExist(timeout: 5), "More must offer Save Without Connecting for a new connection")
        saveOnly.click()

        XCTAssertTrue(waitForPredicate(timeout: 10) { !editor.exists }, "Save Without Connecting must end the editor sheet")
        let list = welcomeConnectionList(in: welcome)
        XCTAssertTrue(
            welcomeConnectionRow(named: name, in: list).waitToExist(timeout: 10),
            "The saved connection must be listed in Welcome"
        )
    }

    // A segment of the pane tabs is a radio button named by its title.
    private func showPane(_ title: String, in editor: XCUIElement) {
        let tabs = editor.descendants(matching: .any)["connection-editor-panes"]
        let segment = tabs.radioButtons[title]
        XCTAssertTrue(waitUntilHittable(segment, timeout: 10), "The editor must offer the \(title) tab")
        segment.click()
    }

    private func replaceText(in field: XCUIElement, with text: String) {
        XCTAssertTrue(waitUntilHittable(field, timeout: 10))
        field.click()
        field.typeKey("a", modifierFlags: .command)
        field.typeText(text)
    }
}
