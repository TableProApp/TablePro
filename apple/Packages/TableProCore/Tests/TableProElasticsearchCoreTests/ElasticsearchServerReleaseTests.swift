import TableProElasticsearchCore
import Testing

struct ElasticsearchServerReleaseTests {
    @Test("Elasticsearch reports a number and no distribution")
    func elasticsearch() {
        let release = ElasticsearchServerRelease(versionInfo: ["number": "8.15.0", "build_flavor": "default"])
        #expect(release.product == "Elasticsearch")
        #expect(release.version == "8.15.0")
        #expect(release.report == nil)
    }

    @Test("OpenSearch names itself in the distribution")
    func openSearch() {
        let release = ElasticsearchServerRelease(versionInfo: ["number": "3.2.0", "distribution": "opensearch"])
        #expect(release.product == "OpenSearch")
        #expect(release.version == "3.2.0")
    }

    @Test("A snapshot build shows its release and reports the whole number")
    func snapshot() {
        let release = ElasticsearchServerRelease(versionInfo: ["number": "8.16.0-SNAPSHOT"])
        #expect(release.version == "8.16.0")
        #expect(release.report == "8.16.0-SNAPSHOT")
    }

    @Test("Case-insensitive queries need Elasticsearch 7.10, and every OpenSearch has them")
    func caseInsensitiveQueries() {
        #expect(ElasticsearchServerRelease(versionInfo: ["number": "8.15.0"]).supportsCaseInsensitiveQueries)
        #expect(ElasticsearchServerRelease(versionInfo: ["number": "7.10.2"]).supportsCaseInsensitiveQueries)
        #expect(!ElasticsearchServerRelease(versionInfo: ["number": "7.9.3"]).supportsCaseInsensitiveQueries)
        #expect(!ElasticsearchServerRelease(versionInfo: ["number": "6.8.23"]).supportsCaseInsensitiveQueries)
        let openSearch = ElasticsearchServerRelease(versionInfo: ["number": "2.11.0", "distribution": "opensearch"])
        #expect(openSearch.supportsCaseInsensitiveQueries)
        #expect(ElasticsearchServerRelease(versionInfo: nil).supportsCaseInsensitiveQueries)
    }

    @Test("A root answer without a version object names the product alone")
    func noVersion() {
        let release = ElasticsearchServerRelease(versionInfo: nil)
        #expect(release.product == "Elasticsearch")
        #expect(release.version == nil)
        #expect(release.report == nil)
    }
}
