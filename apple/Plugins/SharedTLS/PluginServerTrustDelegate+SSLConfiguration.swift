import TableProPluginKit

nonisolated extension PluginServerTrustDelegate {
    // Reads every file the connection's SSL settings name, so a driver that builds its delegate here ignores none.
    // `skipsVerification` is the driver's own toggle; a mode that checks no certificate skips as well.
    convenience init(ssl: SSLConfiguration, skipsVerification: Bool, serverName: String?) throws {
        let skips = skipsVerification || (ssl.isEnabled && !ssl.verifiesCertificate)
        self.init(
            skipsVerification: skips,
            serverTrust: try skips ? nil : PluginServerTrust.make(for: ssl, serverName: serverName),
            clientCredential: try PluginClientCertificate.credential(for: ssl)
        )
    }
}
