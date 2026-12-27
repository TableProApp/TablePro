import Foundation
import TableProFFI
import TableProPluginKit

nonisolated struct OracleDebugFailureText: Error, PluginDriverError {
    let message: String
    var detail: String?

    var pluginErrorMessage: String { message }
    var pluginErrorDetail: String? { detail }
}

nonisolated enum OracleDebugText {
    static let fallbackSuffix = String(localized: "Debugging through DBMS_DEBUG instead.")

    static func kindName(_ kind: EngineDebugUnitKind) -> String {
        switch kind {
        case .procedure: return String(localized: "Procedure")
        case .function: return String(localized: "Function")
        case .package, .packageBody: return String(localized: "Package")
        case .trigger: return String(localized: "Trigger")
        case .type, .typeBody: return String(localized: "Type")
        }
    }

    static func unitUnreadable(_ name: String) -> String {
        String(format: String(localized: "TablePro can't read %@. Check that this account can see its source."), name)
    }

    static func noEntryPoints(_ name: String) -> String {
        String(format: String(localized: "%@ has no public procedure or function to start from."), name)
    }

    static func invalidPorts(_ text: String) -> String {
        String(format: String(localized: "“%@” isn't a port or a range of ports, such as 4000-4999."), text)
    }

    static func planOutdated(_ name: String) -> String {
        String(format: String(localized: "%@ changed since its arguments were entered, so TablePro didn't start it."), name)
    }

    static func line(for notice: EngineDebugNotice) -> String {
        switch notice {
        case let .connectedBack(host, port):
            return String(format: String(localized: "Debugging through DBMS_DEBUG_JDWP. The database connected to TablePro at %@."), "\(host):\(port)")
        case let .fellBack(failure, host, port):
            return connectBackSentence(failure, host: host, port: port) + " " + fallbackSuffix
        case .usingServerSessions(.chosen):
            return String(localized: "Debugging through DBMS_DEBUG.")
        case .usingServerSessions(.noDebuggerHost):
            return String(localized: """
                No debugger host is set. On an encrypted connection, TablePro leaves it empty because the server's debug \
                connection isn't encrypted.
                """) + " " + fallbackSuffix
        case let .breakpointHasNoCode(unit, line):
            return String(format: String(localized: "Line %1$d of %2$@ has no code to stop at."), Int(line), unit.name)
        case let .breakpointMoved(unit, from, to):
            return String(
                format: String(localized: "The breakpoint on line %1$d of %2$@ moved to line %3$d, the next line with code."),
                Int(from), unit.name, Int(to)
            )
        case .serverOutput(let text):
            return text
        }
    }

    private static func connectBackSentence(_ failure: EngineConnectBackFailure, host: String, port: UInt16?) -> String {
        let address = port.map { "\(host):\($0)" } ?? host
        switch failure {
        case .notAllowedByServer:
            return String(format: String(localized: """
                The database isn't allowed to connect to TablePro at %@ (ORA-24247). A DBA can allow it with \
                DBMS_NETWORK_ACL_ADMIN.APPEND_HOST_ACE and the jdwp privilege.
                """), address)
        case .unreachable:
            return String(format: String(localized: "The database couldn't reach TablePro at %@."), address)
        case .notProvided:
            return String(localized: "This database doesn't provide DBMS_DEBUG_JDWP.")
        case .timedOut:
            return String(format: String(localized: "The database didn't connect to TablePro at %@ in time."), address)
        case .noFreePort:
            return String(localized: "No port in the Debugger Ports range is free on this Mac.")
        case .handshakeFailed:
            return String(localized: "The connection from the database didn't complete the debugger handshake.")
        case .noDebuggerHost:
            return String(localized: "DBMS_DEBUG_JDWP needs a Debugger Host for the database to connect back to.")
        case .unexpectedPeer(let addresses):
            return String(
                format: String(localized: "A connection came from %@, which isn't the database server's address, so TablePro closed it."),
                addresses.joined(separator: ", ")
            )
        case .privilegeMissing:
            return sessionPrivilegeMissing
        case .other(let message):
            return message
        }
    }

    static func error(for error: any Error, host: String?) -> any Error {
        guard let debug = error as? EngineDebugError else { return error }
        switch debug {
        case .Cancelled:
            return CancellationError()
        case .Failed(let info):
            return OracleEngineErrorMapping(stage: .statement(heldTransaction: false)).error(for: info)
        case .UnitUnreadable(let name):
            return OracleDebugFailureText(message: unitUnreadable(name))
        case .NoEntryPoints(let name):
            return OracleDebugFailureText(message: noEntryPoints(name))
        case .PlanOutdated(let name):
            return OracleDebugFailureText(
                message: planOutdated(name),
                detail: String(localized: "Choose Debug Again to start the version the database has now.")
            )
        case .EntryMissed(let name):
            return OracleDebugFailureText(
                message: String(format: String(localized: "%@ ran without stopping at its first line. Its changes were rolled back."), name),
                detail: String(localized: "Choose Debug Again to try once more.")
            )
        case .InvalidPorts(let text):
            return OracleDebugFailureText(message: invalidPorts(text))
        case let .SessionPrivilegeMissing(user, serverMessage):
            return OracleDebugFailureText(
                message: sessionPrivilegeMissing,
                detail: user.map {
                    String(format: String(localized: "A DBA can grant it with GRANT DEBUG CONNECT SESSION TO %@."), $0)
                } ?? serverMessage
            )
        case let .UnitPrivilegeMissing(schema, name, user, _):
            return unitPrivilegeMissing("\(schema).\(name)", user: user)
        case let .StartRefused(_, serverMessage):
            return OracleDebugFailureText(message: String(localized: "The debugger couldn't start."), detail: serverMessage)
        case .ConnectBack(let failure):
            return OracleDebugFailureText(
                message: connectBackSentence(failure, host: host ?? "", port: nil),
                detail: connectBackAdvice(failure)
            )
        case .NotPaused, .Ended:
            return OracleDebugFailureText(message: String(localized: "The debug session has ended."))
        case let .ArgumentTakesNoText(name, typeName):
            return OracleDebugFailureText(
                message: String(format: String(localized: "TablePro can't turn text into a %2$@ value for %1$@."), name, typeName),
                detail: String(localized: "Pass NULL or leave it at its default.")
            )
        case let .ArgumentInvalid(name, typeName, text):
            return OracleDebugFailureText(
                message: String(format: String(localized: "“%1$@” isn't a %2$@ value for %3$@."), text, typeName, name)
            )
        case let .ArgumentUndeclarable(name, typeName):
            return OracleDebugFailureText(
                message: String(format: String(localized: "TablePro can't pass any value of type %2$@ to %1$@."), name, typeName),
                detail: String(localized: "Debug it from a routine that calls it with that value.")
            )
        case let .AmbiguousDefaults(subprogram, parameters):
            return ambiguousDefaults(subprogram, parameters: parameters)
        case .AmbiguousCall(let subprogram):
            return OracleDebugFailureText(
                message: String(format: String(localized: "This call matches more than one overload of %@, so Oracle can't run it (PLS-00307)."), subprogram),
                detail: String(localized: "Debug it from a routine that calls it with arguments only this overload takes.")
            )
        case .SourceUnavailable:
            return OracleDebugFailureText(message: String(localized: "TablePro can't read this unit's source."))
        case .DebuggerRefused(let number):
            return OracleDebugFailureText(
                message: String(localized: "The database's debugger refused the request."),
                detail: String(format: String(localized: "JDWP error %d."), Int(number))
            )
        case .DebuggerSilent:
            return OracleDebugFailureText(message: String(localized: "The database's debugger stopped answering, so the session ended."))
        case .UnreadableReply:
            return OracleDebugFailureText(message: String(localized: "The database's debugger sent data TablePro can't read, so the session ended."))
        }
    }

    private static let sessionPrivilegeMissing = String(localized: "Debugging needs the DEBUG CONNECT SESSION privilege.")

    private static func unitPrivilegeMissing(_ qualified: String, user: String) -> OracleDebugFailureText {
        OracleDebugFailureText(
            message: String(format: String(localized: "Debugging %@ needs the DEBUG privilege on it."), qualified),
            detail: String(
                format: String(localized: "A DBA can grant it with GRANT DEBUG ON %1$@ TO %2$@, or grant DEBUG ANY PROCEDURE."),
                qualified, user
            )
        )
    }

    private static func ambiguousDefaults(_ subprogram: String, parameters: [String]) -> OracleDebugFailureText {
        // String(localized:) does not inflect, so the plural is its own key.
        let format = parameters.count == 1
            ? String(localized: "Give %1$@ a value. Left at its default, the call also matches another overload of %2$@.")
            : String(localized: "Give %1$@ values. Left at their defaults, the call also matches another overload of %2$@.")
        return OracleDebugFailureText(
            message: String(format: format, ListFormatter.localizedString(byJoining: parameters), subprogram),
            detail: String(localized: "Oracle can't tell the overloads apart without it (PLS-00307), and TablePro can't read the default to pass it.")
        )
    }

    // What the person can do about each way the database failed to connect back.
    static func connectBackAdvice(_ failure: EngineConnectBackFailure) -> String? {
        switch failure {
        case .notAllowedByServer:
            return String(localized: "Or choose DBMS_DEBUG as the protocol, which needs no ACL entry.")
        case .unreachable(let message):
            return message + "\n" + String(localized: "Set Debugger Host to an address the server can reach, or choose DBMS_DEBUG as the protocol.")
        case .timedOut:
            return String(localized: "Set Debugger Host to an address the server can reach, or choose DBMS_DEBUG as the protocol.")
        case .notProvided, .handshakeFailed:
            return String(localized: "Choose DBMS_DEBUG as the protocol.")
        case .noFreePort:
            return String(localized: "Choose other Debugger Ports, or DBMS_DEBUG as the protocol.")
        case .noDebuggerHost:
            return String(localized: "Set Debugger Host to an address the database server can reach this Mac at, or choose DBMS_DEBUG as the protocol.")
        case .unexpectedPeer:
            return String(localized: "If the server reaches this Mac through NAT or a load balancer, choose DBMS_DEBUG as the protocol.")
        case .privilegeMissing:
            return nil
        case .other(let message):
            return message
        }
    }

    static func failure(_ failure: EngineDebugFailure) -> (message: String, detail: String?) {
        switch failure {
        case .routineFailed(let message):
            return (String(localized: "The routine raised an error. Its changes were rolled back."), message.isEmpty ? nil : message)
        case .stopped:
            return (String(localized: "Stopped. The routine's changes were rolled back."), nil)
        case .stillRunning(let session):
            let text = stillRunning(session)
            return (text.message, text.detail)
        case .connectionLost(let message):
            return (String(localized: "The debug session's connection closed."), message)
        }
    }

    static func stillRunning(_ session: EngineDebugServerSession?) -> (message: String, detail: String) {
        let message = String(localized: "TablePro couldn't confirm that the routine ended. It may still be running on the server.")
        let rollback = String(localized: "Its uncommitted work rolls back when it ends.")
        guard let session else {
            return (message, rollback + " " + String(localized: "A user with ALTER SYSTEM can find its session in V$SESSION and end it with ALTER SYSTEM KILL SESSION."))
        }
        guard let serial = session.serial, let endStatement = session.endStatement else {
            return (message, String(format: String(localized: "Session SID %d. %@"), Int(session.id), rollback))
        }
        return (message, String(
            format: String(localized: "Session SID %1$d, SERIAL# %2$d. %3$@ A user with ALTER SYSTEM can end it now with %4$@."),
            Int(session.id), Int(serial), rollback, endStatement
        ))
    }

    // Nil is SQL NULL, so a value the debugger can't read is said in words.
    static func text(for value: EngineDebugValue) -> String? {
        switch value {
        case .text(let text):
            return text
        case .record(let members):
            return "(" + members.map { "\($0.name) => \($0.value ?? "NULL")" }.joined(separator: ", ") + ")"
        case .collection(let count):
            guard let count else { return String(localized: "Collection") }
            // String(localized:) does not inflect, so the singular is its own key.
            if count == 1 { return String(localized: "Collection of 1 element") }
            return String(format: String(localized: "Collection of %d elements"), Int(clamping: count))
        case .unreadable:
            return String(localized: "Not readable")
        }
    }
}
