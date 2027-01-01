import Foundation
import TableProElasticsearchCore
import Testing

struct ElasticsearchNodesTests {
    private static func urls(_ list: String?, host: String = "", port: Int = 0, useTLS: Bool = false) -> [String] {
        ElasticsearchNodes.nodes(hostList: list, host: host, port: port, useTLS: useTLS).map(\.baseURL.absoluteString)
    }

    @Test("https:// always means TLS, and any other entry goes by the SSL mode")
    func schemes() {
        #expect(Self.urls("HTTPS://a, b:9201") == ["https://a:443", "http://b:9201"])
        #expect(Self.urls("http://a,b", useTLS: true) == ["https://a:80", "https://b:9200"])
        let nodes = ElasticsearchNodes.nodes(hostList: "https://a,b", host: "", port: 0, useTLS: false)
        #expect(nodes.map(\.usesTLS) == [true, false])
    }

    @Test("An entry the driver can't read is left out, and an empty list falls back to Host and Port")
    func fallback() {
        #expect(Self.urls("ftp://a,https://b") == ["https://b:443"])
        #expect(Self.urls("ftp://a", host: "c").isEmpty)
        #expect(Self.urls(" , ", host: "https://c", port: 9_243) == ["https://c:443"])
        #expect(Self.urls(nil, port: 9_243) == ["http://localhost:9243"])
    }
}
