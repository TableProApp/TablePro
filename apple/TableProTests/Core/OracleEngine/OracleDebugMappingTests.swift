import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleDebugMappingTests {
    private let body = EngineDebugUnit(identity: "PACKAGE BODY/APP/PKG", schema: "APP", name: "PKG", kind: .packageBody)

    private func text(_ error: EngineDebugError, host: String? = nil) -> OracleDebugFailureText? {
        OracleDebugText.error(for: error, host: host) as? OracleDebugFailureText
    }

    @Test("The start sheet asks for the protocol, and for a host and ports only where the server connects back")
    func options() throws {
        let rule = EngineDebugOptionRule(option: "oracleDebugProtocol", values: ["automatic", "jdwp"])
        let fields = [
            EngineDebugOption(
                id: "oracleDebugProtocol", choices: ["automatic", "jdwp", "dbmsDebug"], defaultValue: "automatic", shownWhen: nil
            ),
            EngineDebugOption(id: "oracleDebuggerHost", choices: [], defaultValue: "10.0.0.5", shownWhen: rule),
            EngineDebugOption(id: "oracleDebuggerPorts", choices: [], defaultValue: "4000-4999", shownWhen: rule),
        ].map(OracleDebugMapping.option)

        #expect(fields.map(\.defaultValue) == ["automatic", "10.0.0.5", "4000-4999"])
        guard case .dropdown(let choices) = fields[0].fieldType else {
            Issue.record("The protocol should be a menu")
            return
        }
        #expect(choices.map(\.value) == ["automatic", "jdwp", "dbmsDebug"])
        #expect(fields[1].visibleWhen?.values == ["automatic", "jdwp"])
        #expect(fields[1].note?.contains("encrypted") == true)
        #expect(fields[0].note == nil && fields[2].note == nil)
    }

    @Test("Compiling a package for debug says what other sessions lose, and compiling a procedure does not")
    func preparation() {
        func informativeText(resets: Bool) -> String? {
            OracleDebugMapping.preparation(EngineDebugPreparation(
                reason: .compileForDebug(name: "PKG", resetsPackageState: resets), statements: ["ALTER PACKAGE x"]
            )).informativeText
        }
        #expect(informativeText(resets: true)?.contains("ORA-04068") == true)
        #expect(informativeText(resets: false)?.contains("ORA-04068") == false)
    }

    @Test("A request carries its arguments, breakpoints, the schema the tab is on and the startup commands")
    func request() {
        let request = PluginDebugRequest(
            entryPoint: PluginDebugEntryPoint(identity: "PROCEDURE/APP/P", displayName: "P", parameters: []),
            arguments: [
                PluginDebugArgument(parameterName: "A", value: .text("1")),
                PluginDebugArgument(parameterName: "B", value: .null),
                PluginDebugArgument(parameterName: "C", value: .defaultValue),
            ],
            breakpoints: [PluginDebugBreakpoint(unitIdentity: "PROCEDURE/APP/P", line: 4)]
        )

        let mapped = OracleDebugMapping.request(request, schema: "APP", startup: ["ALTER SESSION SET NLS_LANGUAGE = FRENCH"])

        #expect(mapped.entryPoint == "PROCEDURE/APP/P")
        #expect(mapped.arguments.map(\.value) == [.text(text: "1"), .null, .default])
        #expect(mapped.breakpoints == [EngineDebugBreakpoint(unitIdentity: "PROCEDURE/APP/P", line: 4)])
        #expect(mapped.schema == "APP")
        #expect(mapped.startup == ["ALTER SESSION SET NLS_LANGUAGE = FRENCH"])
    }

    @Test("A missing grant names the statement a DBA runs, or the server's words when it refused")
    func missingPrivileges() {
        #expect(text(.SessionPrivilegeMissing(user: "HR", serverMessage: nil))?.detail?
            .contains("GRANT DEBUG CONNECT SESSION TO HR") == true)
        #expect(text(.SessionPrivilegeMissing(user: nil, serverMessage: "ORA-01031"))?.detail == "ORA-01031")
        #expect(text(.UnitPrivilegeMissing(schema: "APP", name: "PKG", user: "HR", serverMessage: nil))?.detail?
            .contains("GRANT DEBUG ON APP.PKG TO HR") == true)
    }

    @Test("A server that can't connect back names the address it tried and what to do")
    func connectBack() {
        let refused = text(.ConnectBack(failure: .notAllowedByServer), host: "10.0.0.5")
        #expect(refused?.message.contains("10.0.0.5") == true)
        #expect(refused?.detail?.contains("DBMS_DEBUG") == true)
        let fellBack = OracleDebugText.line(for: .fellBack(failure: .timedOut, host: "10.0.0.5", port: 4_000))
        #expect(fellBack.contains("10.0.0.5:4000"))
        #expect(fellBack.hasSuffix(OracleDebugText.fallbackSuffix))
    }

    @Test("A start that was turned away says what changed, what didn't stop, or which value was wrong")
    func turnedAway() {
        #expect(text(.PlanOutdated(name: "PKG"))?.message.contains("PKG") == true)
        #expect(text(.PlanOutdated(name: "PKG"))?.detail?.contains("Debug Again") == true)
        #expect(text(.EntryMissed(name: "P"))?.message.contains("rolled back") == true)
        let invalid = text(.ArgumentInvalid(name: "P_ID", typeName: "NUMBER", text: "abc"))?.message
        #expect(invalid?.contains("abc") == true && invalid?.contains("NUMBER") == true && invalid?.contains("P_ID") == true)
    }

    @Test("A cancelled start is a cancellation, and the core's own errors keep their wording")
    func otherErrors() {
        #expect(OracleDebugText.error(for: EngineDebugError.Cancelled, host: nil) is CancellationError)
        let lost = EngineDebugError.Failed(info: ErrorInfo(
            code: "driver.connection_lost", codes: ["driver.connection_lost"], message: "", server: nil,
            path: nil, secret: nil, hostKey: nil, tlsFailure: nil
        ))
        #expect((OracleDebugText.error(for: lost, host: nil) as? OracleEngineError)?.failure == .connectionClosed)
    }

    @Test("A stop maps to where the routine is, what it returned, or why it ended")
    func stops() {
        guard case .paused(let location) = OracleDebugMapping.stop(
            .paused(location: EngineDebugLocation(unit: body, line: 12))
        ) else {
            Issue.record("A pause should stay a pause")
            return
        }
        #expect(location.line == 12)
        #expect(location.unit.displayName == "APP.PKG")

        guard case .finished(let result) = OracleDebugMapping.stop(.finished(values: [
            EngineDebugResultValue(name: "RETURN", typeName: "NUMBER", value: "42"),
            EngineDebugResultValue(name: "P_OUT", typeName: "VARCHAR2", value: nil),
        ])) else {
            Issue.record("A finished routine should finish")
            return
        }
        #expect(result?.columns == ["RETURN", "P_OUT"])
        #expect(result?.rows == [[.text("42"), .null]])

        guard case .failed(_, let detail) = OracleDebugMapping.stop(
            .failed(failure: .routineFailed(serverMessage: "ORA-01476"))
        ) else {
            Issue.record("A raised error should fail")
            return
        }
        #expect(detail == "ORA-01476")
    }

    @Test("A session that may still run is named with the statement that ends it")
    func stillRunning() {
        let session = EngineDebugServerSession(
            id: 41, serial: 7, instance: nil, endStatement: "ALTER SYSTEM KILL SESSION '41,7' IMMEDIATE"
        )
        #expect(OracleDebugText.stillRunning(session).detail.contains("ALTER SYSTEM KILL SESSION '41,7' IMMEDIATE"))
        #expect(OracleDebugText.stillRunning(nil).detail.contains("V$SESSION"))
    }

    @Test("Values read as text, NULL as nothing, and a value the debugger can't read says so")
    func values() {
        #expect(OracleDebugText.text(for: .text(text: nil)) == nil)
        #expect(OracleDebugText.text(for: .record(members: [
            EngineDebugMember(name: "A", value: "1"), EngineDebugMember(name: "B", value: nil),
        ])) == "(A => 1, B => NULL)")
        #expect(OracleDebugText.text(for: .unreadable) != nil)
    }
}
