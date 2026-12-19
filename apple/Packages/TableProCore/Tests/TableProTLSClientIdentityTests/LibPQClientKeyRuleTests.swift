import TableProTLSClientIdentity
import Testing

struct LibPQClientKeyRuleTests {
    @Test(
        "A client key libpq would read as an OpenSSL engine is caught",
        arguments: ["/tmp/team-repo/libclient.dylib:key", "engine:key", "/repo/libclient.dylib:\u{301}key", ":"]
    )
    func colonNamesAnEngine(path: String) {
        #expect(LibPQClientKeyRule.namesEngine(clientKeyPath: path, sslEnabled: true))
    }

    @Test("A key file path, or no key, is read as a file", arguments: ["", "/Users/me/.postgresql/postgresql.key", "~/keys/a b.key"])
    func pathIsAFile(path: String) {
        #expect(!LibPQClientKeyRule.namesEngine(clientKeyPath: path, sslEnabled: true))
    }

    @Test("With SSL off libpq never reads the key")
    func unusedKeyIsLeftAlone() {
        #expect(!LibPQClientKeyRule.namesEngine(clientKeyPath: "/keys/a:b.key", sslEnabled: false))
    }
}
