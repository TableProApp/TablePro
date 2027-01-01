import Foundation
import TableProKafkaCore
import TableProPluginKit

struct KafkaConnectTimeout: Equatable, Sendable {
    static let defaultMilliseconds = 30_000

    let milliseconds: Int
    let reconnectMilliseconds: Int

    init(additionalFields: [String: String]) {
        reconnectMilliseconds = PluginConnectTimeout.configuredMilliseconds(
            in: additionalFields,
            default: PluginConnectTimeout.configuredMilliseconds(
                in: additionalFields,
                key: KafkaConnectionField.connectTimeout,
                default: Self.defaultMilliseconds
            )
        )
        milliseconds = PluginConnectTimeout.milliseconds(in: additionalFields, default: reconnectMilliseconds)
    }
}

struct KafkaConnectDeadline: Sendable {
    private let expiresAt: TimeInterval

    init(timeout: KafkaConnectTimeout, now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        self.init(milliseconds: timeout.milliseconds, now: now)
    }

    init(milliseconds: Int, now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        expiresAt = now + TimeInterval(milliseconds) / 1_000
    }

    func remainingMilliseconds(now: TimeInterval = ProcessInfo.processInfo.systemUptime) -> Int? {
        let remaining = Int(((expiresAt - now) * 1_000).rounded(.up))
        return remaining > 0 ? remaining : nil
    }

    /// An equal share of what is left for each of `attempts`, so one endpoint that never answers
    /// cannot spend the time the others need.
    func remainingMilliseconds(
        sharedBy attempts: Int,
        now: TimeInterval = ProcessInfo.processInfo.systemUptime
    ) -> Int? {
        guard let remaining = remainingMilliseconds(now: now) else { return nil }
        return max(1, remaining / max(attempts, 1))
    }
}

/// The field ids the connection form writes into `additionalFields`, and the small amount of
/// interpretation the driver does on the way back out.
///
/// These live in one place because the app has to name two of them too: `bootstrapServers` is
/// a host-list field the tunnel adapter clears, and `brokerRouting` is what the tunnel adapter
/// pins. A second spelling anywhere would be a silent mismatch.
enum KafkaConnectionField {
    static let bootstrapServers = "kafkaBootstrapServers"
    static let securityProtocol = KafkaSecurityProtocol.fieldID
    static let saslMechanism = "kafkaSaslMechanism"
    static let brokerRouting = "kafkaBrokerRouting"
    static let connectTimeout = "kafkaConnectTimeout"
    // The app reads these to fetch schemas; the driver never does.
    static let schemaRegistryUrl = "schemaRegistryUrl"
    static let schemaRegistryUsername = "schemaRegistryUsername"
    static let schemaRegistryPassword = "schemaRegistryPassword"

    static func resolvedProtocol(from fields: [String: String]) -> KafkaSecurityProtocol {
        KafkaSecurityProtocol(fieldValue: fields[securityProtocol])
    }

    /// SASL is used only when the security protocol asks for it. Reading the mechanism alone
    /// would authenticate on a PLAINTEXT listener, which fails in a way that reads like bad
    /// credentials rather than like a misconfigured protocol.
    static func mechanism(from fields: [String: String]) -> KafkaSASLMechanism? {
        guard resolvedProtocol(from: fields).usesSASL else { return nil }
        let rawMechanism = fields[saslMechanism] ?? KafkaSASLMechanism.plain.rawValue
        return KafkaSASLMechanism(rawValue: rawMechanism) ?? .plain
    }

    static func effectiveSSL(_ ssl: SSLConfiguration, fields: [String: String]) -> SSLConfiguration {
        var resolved = ssl
        resolved.mode = resolvedProtocol(from: fields).mode(ssl.mode, off: .disabled, strictest: .verifyIdentity)
        return resolved
    }

    /// The form's list, else Host and Port: a tunnel clears the list and points Host and Port at
    /// its local forward. A list saved before it replaced Host and Port named only the extra
    /// brokers, so a Host missing from the list is still dialed, after the list.
    static func bootstrapEndpoints(
        host: String,
        port: Int,
        fields: [String: String],
        defaultPort: Int
    ) -> [KafkaEndpoint] {
        let listed = (fields[bootstrapServers] ?? "")
            .split(separator: ",")
            .compactMap { KafkaEndpoint.parse(String($0), defaultPort: defaultPort) }
        let primary = KafkaEndpoint(host: host.isEmpty ? "127.0.0.1" : host, port: port > 0 ? port : defaultPort)
        if listed.isEmpty { return [primary] }
        return host.isEmpty || listed.contains(primary) ? listed : listed + [primary]
    }

    static func fields() -> [ConnectionField] {
        [
            ConnectionField(
                id: bootstrapServers,
                label: String(localized: "Bootstrap Servers"),
                placeholder: "localhost:9092",
                required: false,
                fieldType: .hostList,
                section: .connection
            ),
            ConnectionField(
                id: KafkaSecurityProtocol.fieldID,
                label: String(localized: "Security Protocol"),
                required: true,
                defaultValue: KafkaSecurityProtocol.plaintext.rawValue,
                fieldType: .dropdown(options: [
                    .init(value: KafkaSecurityProtocol.plaintext.rawValue, label: "PLAINTEXT"),
                    .init(value: KafkaSecurityProtocol.ssl.rawValue, label: "SSL"),
                    .init(value: KafkaSecurityProtocol.saslPlaintext.rawValue, label: "SASL_PLAINTEXT"),
                    .init(value: KafkaSecurityProtocol.saslSSL.rawValue, label: "SASL_SSL")
                ]),
                section: .connection
            ),
            ConnectionField(
                id: saslMechanism,
                label: String(localized: "SASL Mechanism"),
                required: true,
                defaultValue: KafkaSASLMechanism.plain.rawValue,
                fieldType: .dropdown(options: [
                    .init(value: KafkaSASLMechanism.plain.rawValue, label: "PLAIN"),
                    .init(value: KafkaSASLMechanism.scramSHA256.rawValue, label: "SCRAM-SHA-256"),
                    .init(value: KafkaSASLMechanism.scramSHA512.rawValue, label: "SCRAM-SHA-512")
                ]),
                section: .authentication,
                visibleWhen: FieldVisibilityRule(
                    fieldId: securityProtocol,
                    values: [KafkaSecurityProtocol.saslPlaintext.rawValue, KafkaSecurityProtocol.saslSSL.rawValue]
                )
            ),
            ConnectionField(
                id: brokerRouting,
                label: String(localized: "Broker Addresses"),
                required: false,
                defaultValue: KafkaBrokerRouting.advertised.rawValue,
                fieldType: .dropdown(options: [
                    .init(
                        value: KafkaBrokerRouting.advertised.rawValue,
                        label: String(localized: "Use the addresses the cluster advertises")
                    ),
                    .init(
                        value: KafkaBrokerRouting.bootstrapOnly.rawValue,
                        label: String(localized: "Only use the bootstrap address")
                    )
                ]),
                section: .advanced
            ),
            ConnectionField(
                id: schemaRegistryUrl,
                label: String(localized: "Schema Registry URL"),
                placeholder: "http://localhost:8081",
                required: false,
                section: .authentication
            ),
            ConnectionField(
                id: schemaRegistryUsername,
                label: String(localized: "Schema Registry User"),
                required: false,
                section: .authentication
            ),
            ConnectionField(
                id: schemaRegistryPassword,
                label: String(localized: "Schema Registry Password"),
                required: false,
                fieldType: .secure,
                section: .authentication
            )
        ]
    }
}
