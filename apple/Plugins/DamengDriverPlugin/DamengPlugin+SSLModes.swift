import TableProPluginKit

// Through a tunnel's loopback forward the bridge checks the certificate against `tunneledServerName`.
extension DamengPlugin {
    static var sslModesThroughTunnel: [SSLMode] { SSLMode.allCases }
}
