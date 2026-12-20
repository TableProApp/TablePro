import Foundation

// libpq reads a client key holding a colon as engine:key and hands the part before it to OpenSSL's ENGINE_by_id, which
// loads an engine given as a path as a library. One rule for the driver and for pg_dump and pg_restore.
public enum LibPQClientKeyRule {
    // With SSL off libpq opens no TLS and never reads the key.
    public static func namesEngine(clientKeyPath: String, sslEnabled: Bool) -> Bool {
        sslEnabled && clientKeyPath.utf8.contains(UInt8(ascii: ":"))
    }

    public static var refusalMessage: String {
        String(localized: """
            The client key path holds a colon, which PostgreSQL reads as an OpenSSL engine and not as a file. Move or \
            rename the key.
            """)
    }
}
