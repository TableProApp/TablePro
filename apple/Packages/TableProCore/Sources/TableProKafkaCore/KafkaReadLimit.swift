import Foundation

// A page the read limit stopped before every partition gave its share. The grid shows it with a note on reading further;
// an export or a copy takes a result as the whole answer, so it gets an error instead.
public enum KafkaReadLimit {
    public static func statusMessage(isIncomplete: Bool) -> String? {
        guard isIncomplete else { return nil }
        return String(localized: "Reading stopped at the read limit, so messages can be missing. Refresh to read further.")
    }

    public static func requireWhole(isIncomplete: Bool) throws {
        guard isIncomplete else { return }
        throw KafkaError.refused(String(
            localized: "Reading stopped at the read limit before every partition was read, so the result is incomplete. Run the query again to read further."
        ))
    }
}
