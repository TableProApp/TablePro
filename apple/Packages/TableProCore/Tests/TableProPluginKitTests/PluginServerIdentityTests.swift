import TableProPluginKit
import Testing

struct PluginServerIdentityTests {
    @Test("A server is the default kind, with no version or report")
    func defaults() {
        let identity = PluginServerIdentity(product: "Amazon DynamoDB")
        #expect(identity.kind == .server)
        #expect(identity.version == nil)
        #expect(identity.report == nil)
    }

    @Test("An empty version or report reads as none")
    func emptyIsNone() {
        let identity = PluginServerIdentity(product: "Cloudflare D1", version: "", report: "")
        #expect(identity.version == nil)
        #expect(identity.report == nil)
    }
}
