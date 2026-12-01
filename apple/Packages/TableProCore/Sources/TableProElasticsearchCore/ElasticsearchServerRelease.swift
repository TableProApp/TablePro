public struct ElasticsearchServerRelease: Equatable, Sendable {
    public let product: String
    public let version: String?
    public let report: String?

    // The root endpoint's `version` object. OpenSearch says so in `distribution`; Elasticsearch leaves it out.
    // A snapshot or pre-release build such as "8.16.0-SNAPSHOT" shows as its release.
    public init(versionInfo: [String: Any]?) {
        let distribution = versionInfo?["distribution"] as? String
        product = distribution?.lowercased() == "opensearch" ? "OpenSearch" : "Elasticsearch"
        let number = versionInfo?["number"] as? String ?? ""
        let release = String(number.prefix { $0 != "-" })
        version = release.isEmpty ? nil : release
        report = release == number ? nil : number
    }

    // `case_insensitive` on term, prefix and wildcard queries came in Elasticsearch 7.10. OpenSearch forked from
    // 7.10.2, so every release has it while numbering from 1.
    public var supportsCaseInsensitiveQueries: Bool {
        guard product == "Elasticsearch", let version else { return true }
        let parts = version.split(separator: ".").compactMap { Int($0) }
        guard let major = parts.first else { return true }
        if major != 7 { return major > 7 }
        return (parts.count >= 2 ? parts[1] : 0) >= 10
    }
}
