import Foundation
import TableProPluginKit

// Run through check-http-driver-tls.sh, which makes the certificates and starts the server.

let products = URL(fileURLWithPath: CommandLine.arguments[1])
let folder = URL(fileURLWithPath: CommandLine.arguments[2])
func file(_ name: String) -> String { folder.appendingPathComponent(name).path }

var failures = 0
func check(_ ok: Bool, _ label: String) {
    print(ok ? "PASS" : "FAIL", label)
    if !ok { failures += 1 }
}

let ports = Dictionary(uniqueKeysWithValues: try String(contentsOfFile: file("ports"), encoding: .utf8)
    .split(separator: "\n")
    .map { line -> (String, Int) in
        let parts = line.split(separator: " ")
        return (String(parts[0]), Int(parts[1]) ?? 0)
    })

func requests(from driver: String) throws -> [String] {
    try String(contentsOfFile: file("requests"), encoding: .utf8)
        .split(separator: "\n")
        .map(String.init)
        .filter { $0.hasPrefix(driver + " ") }
}

func plugin(for driver: String) -> (any DriverPlugin)? {
    let bundle = Bundle(url: products.appendingPathComponent("\(driver)DriverPlugin.tableplugin"))
    guard let type = bundle?.principalClass as? NSObject.Type else { return nil }
    return type.init() as? any DriverPlugin
}

// The driver and what connecting threw. SurrealDB's reply is CBOR the server does not write, so connecting to it fails
// after the handshake; what the server logged says whether the certificate went out.
func connect(_ driver: String, ssl: SSLConfiguration) async -> (driver: (any PluginDatabaseDriver)?, error: Error?) {
    guard let plugin = plugin(for: driver) else { return (nil, CocoaError(.executableLoad)) }
    let connection = plugin.createDriver(config: DriverConnectionConfig(
        host: "127.0.0.1", port: ports[driver] ?? 0, username: "", password: "", database: "",
        ssl: ssl,
        additionalFields: ["influxToken": "probe", "influxOrg": "probe", "typesenseApiKey": "probe"]
    ))
    do {
        try await connection.connect()
        return (connection, nil)
    } catch {
        return (nil, error)
    }
}

for name in ports.keys.sorted() {
    let chosen = SSLConfiguration(
        mode: .verifyIdentity, caCertificatePath: file("ca.pem"),
        clientCertificatePath: file("client.pem"), clientKeyPath: file("client.key")
    )
    let connected = await connect(name, ssl: chosen)
    let sent = try requests(from: name)
    check(sent.contains { $0.hasPrefix("\(name) client ") }, "\(name) trusts the chosen CA and sends the client certificate")
    if name != "SurrealDB" {
        check(connected.error == nil, "\(name) connects: \(connected.error?.localizedDescription ?? "yes")")
    }

    var otherCA = chosen
    otherCA.caCertificatePath = file("other.pem")
    let distrusted = await connect(name, ssl: otherCA)
    check(distrusted.error is SSLHandshakeError, "\(name) refuses another CA: \(distrusted.error?.localizedDescription ?? "no")")

    var unchecked = chosen
    unchecked.mode = .required
    unchecked.caCertificatePath = ""
    _ = await connect(name, ssl: unchecked)
    check(try requests(from: name).count > sent.count, "\(name) checks nothing with Required, and still sends the certificate")

    var withoutKey = chosen
    withoutKey.clientKeyPath = ""
    let keyless = await connect(name, ssl: withoutKey)
    check(keyless.error?.localizedDescription.contains("client key") == true, "\(name) asks for the missing key")

    let anonymous = await connect(name, ssl: SSLConfiguration(mode: .verifyIdentity, caCertificatePath: file("ca.pem")))
    check(anonymous.error != nil, "\(name) without a client certificate: \(anonymous.error?.localizedDescription ?? "connected")")

    if name == "Elasticsearch", let driver = connected.driver {
        for endpoint in ["_bulk", "_msearch"] {
            let request = "POST /\(endpoint)\n{\"index\":{\"_index\":\"orders\"}}\n{\"total\":1}\n"
            do {
                _ = try await driver.execute(query: request)
                check(true, "Elasticsearch accepts \(endpoint)")
            } catch {
                check(false, "Elasticsearch accepts \(endpoint): \(error.localizedDescription)")
            }
        }
        do {
            _ = try await driver.execute(query: "POST /refused/_bulk\n{\"index\":{\"_id\":\"1\"}}\n{\"total\":\"many\"}")
            check(false, "Elasticsearch reports a bulk operation that failed")
        } catch {
            check(error.localizedDescription.contains("refused/1"), "Elasticsearch reports: \(error.localizedDescription)")
        }
    }
}
exit(failures == 0 ? 0 : 1)
