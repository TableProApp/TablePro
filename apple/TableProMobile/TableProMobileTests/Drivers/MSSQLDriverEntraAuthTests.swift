import TableProDatabase
import TableProModels
import TableProPluginKit
import XCTest

@testable import TableProMobile

/// Deterministic tests for Microsoft Entra ID on the iOS MSSQL driver. The driver resolves a
/// token before it opens a socket, so a connection that cannot produce one fails at the token
/// step with no server and no network.
final class MSSQLDriverEntraAuthTests: XCTestCase {
    private func connection(fields: [String: String]) -> DatabaseConnection {
        DatabaseConnection(
            name: "entra",
            type: .mssql,
            host: "contoso.database.windows.net",
            port: 1_433,
            username: "",
            database: "master",
            additionalFields: fields
        )
    }

    func testEntraWithoutClientIDReportsNotConfigured() async {
        let driver = MSSQLDriver(
            connection: connection(fields: ["mssqlAuthMethod": "entra"]),
            password: nil
        )
        do {
            try await driver.connect()
            XCTFail("A connection with no client ID should not reach the server")
        } catch let error as EntraOAuthError {
            XCTAssertEqual(error, .notConfigured)
        } catch {
            XCTFail("Expected EntraOAuthError.notConfigured, got \(error)")
        }
    }

    func testEntraWithClientIDButNoStoredTokenAsksForSignIn() async {
        let driver = MSSQLDriver(
            connection: connection(fields: [
                "mssqlAuthMethod": "entra",
                EntraField.clientId: "11111111-2222-3333-4444-555555555555",
                EntraField.tenantId: "contoso.onmicrosoft.com"
            ]),
            password: nil
        )
        do {
            try await driver.connect()
            XCTFail("A connection with no stored token should not reach the server")
        } catch let error as EntraOAuthError {
            XCTAssertTrue(
                error.needsSignIn,
                "Expected a state the sign-in prompt can recover, got \(error)"
            )
        } catch {
            XCTFail("Expected EntraOAuthError, got \(error)")
        }
    }

    func testEntraIsNoLongerRejectedOutright() async {
        let driver = MSSQLDriver(
            connection: connection(fields: ["mssqlAuthMethod": "entra"]),
            password: nil
        )
        do {
            try await driver.connect()
        } catch let error as DatabaseError {
            XCTAssertFalse(
                error.message.contains("isn't supported on iOS"),
                "Entra ID should reach the token step instead of being rejected"
            )
        } catch {
            // Any non-DatabaseError means it got past the platform rejection, which is the point.
        }
    }

    func testTokenSignInNeverAsksForABrowser() async {
        let driver = MSSQLDriver(
            connection: connection(fields: ["mssqlAuthMethod": "entra", "entraSignIn": "token"]),
            password: nil
        )
        do {
            try await driver.connect()
            XCTFail("A connection with no token should not reach the server")
        } catch let error as DatabaseError {
            XCTAssertTrue(error.message.contains("access token"), "Got: \(error.message)")
        } catch {
            XCTFail("Expected the missing token to be named, got \(error)")
        }
    }

    @MainActor
    func testTheFormFollowsTheSignIn() {
        let browser = ConnectionFormViewModel(editing: connection(fields: ["mssqlAuthMethod": "entra"]))
        XCTAssertEqual(browser.entraSignIn, .browser)
        let token = ConnectionFormViewModel(
            editing: connection(fields: ["mssqlAuthMethod": "entra", "entraSignIn": "token"])
        )
        XCTAssertEqual(token.entraSignIn, .token)
        let password = ConnectionFormViewModel(
            editing: connection(fields: ["mssqlAuthMethod": "sql", "entraSignIn": "token"])
        )
        XCTAssertNil(password.entraSignIn)
        XCTAssertNil(ConnectionFormViewModel().entraSignIn)
    }

    @MainActor
    func testATokenIsNotCarriedToAnotherEngine() {
        let form = ConnectionFormViewModel(
            editing: connection(fields: ["mssqlAuthMethod": "entra", "entraSignIn": "token"])
        )
        form.password = "eyJ0.eyJh.c2ln"
        form.type = .postgresql
        XCTAssertEqual(form.password, "")
        XCTAssertTrue(form.leavesPasswordBehind)
        XCTAssertNil(form.entraSignIn)

        form.type = .mssql
        XCTAssertFalse(form.leavesPasswordBehind)
        XCTAssertEqual(form.entraSignIn, .token)
    }

    @MainActor
    func testTheFormShowsTheTokenSignInAnotherEngineKept() {
        var saved = connection(fields: ["mssqlAuthMethod": "entra", "entraSignIn": "token"])
        saved.type = .redis
        let form = ConnectionFormViewModel(editing: saved)
        form.password = "redis-password"
        XCTAssertNil(form.entraSignIn)
        XCTAssertFalse(form.leavesPasswordBehind)

        form.type = .mssql
        XCTAssertEqual(form.entraSignIn, .token)
        XCTAssertEqual(form.password, "")
        XCTAssertTrue(form.leavesPasswordBehind)
    }
}
