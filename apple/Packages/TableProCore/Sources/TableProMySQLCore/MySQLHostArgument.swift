import Foundation

// mysql_real_connect reads its host argument as more than a name: `key=value;key=value` is a connection string whose
// keys set options such as init-command, local-infile and ssl-verify-server-cert over the handle's own, and
// `name://host` loads a connection plugin. No host name or address holds `=`, `;` or `/`.
public enum MySQLHostArgument {
    private static let connectionStringSyntax = CharacterSet(charactersIn: "=;/")

    public static func isConnectionString(_ host: String) -> Bool {
        host.rangeOfCharacter(from: connectionStringSyntax) != nil
    }

    public static var refusalMessage: String {
        String(localized: "The host cannot be passed to MySQL. Use a host name or an IP address, without “=”, “;” or “/”.")
    }
}
