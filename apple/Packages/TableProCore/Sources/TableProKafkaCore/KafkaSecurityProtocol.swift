// The app compiles this file too, so its review names the SSL mode the driver connects with.
public enum KafkaSecurityProtocol: String, CaseIterable, Sendable {
    case plaintext = "PLAINTEXT"
    case ssl = "SSL"
    case saslPlaintext = "SASL_PLAINTEXT"
    case saslSSL = "SASL_SSL"

    public static let fieldID = "kafkaSecurityProtocol"

    public init(fieldValue: String?) {
        self = fieldValue.flatMap(Self.init(rawValue:)) ?? .plaintext
    }

    public var usesSASL: Bool { self == .saslPlaintext || self == .saslSSL }
    public var usesTLS: Bool { self == .ssl || self == .saslSSL }

    // The protocol says whether the listener speaks TLS, and the mode how strictly to check it. A TLS protocol whose mode
    // is off checks in full, since SASL_SSL over an open socket would send the password in the clear.
    public func mode<Mode: Equatable>(_ given: Mode, off: Mode, strictest: Mode) -> Mode {
        guard usesTLS else { return off }
        return given == off ? strictest : given
    }
}
