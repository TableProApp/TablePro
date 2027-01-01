import TableProKafkaCore
import Testing

struct KafkaSecurityProtocolTests {
    @Test("Only the protocol turns TLS on, and a TLS protocol without a mode checks in full", arguments: [
        (nil, "full", "off"),
        ("ssl", "full", "off"),
        ("PLAINTEXT", "required", "off"),
        ("SASL_PLAINTEXT", "required", "off"),
        ("SSL", "off", "full"),
        ("SASL_SSL", "off", "full"),
        ("SASL_SSL", "required", "required")
    ] as [(String?, String, String)])
    func mode(field: String?, given: String, used: String) {
        #expect(KafkaSecurityProtocol(fieldValue: field).mode(given, off: "off", strictest: "full") == used)
    }
}
