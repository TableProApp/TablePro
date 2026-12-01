import TableProCassandraCore
import Testing

struct CassandraServerReleaseTests {
    @Test("Cassandra names itself by its release_version")
    func cassandra() {
        let release = CassandraServerRelease(releaseVersion: "5.0.2", scyllaVersion: nil)
        #expect(release.product == "Cassandra")
        #expect(release.version == "5.0.2")
        #expect(release.report == nil)
    }

    @Test("ScyllaDB names itself by its own release, not the Cassandra release it reports, and keeps the build")
    func scylla() {
        let release = CassandraServerRelease(releaseVersion: "3.0.8", scyllaVersion: "2026.1.3-0.20260912.abcdef")
        #expect(release.product == "ScyllaDB")
        #expect(release.version == "2026.1.3")
        #expect(release.report == "2026.1.3-0.20260912.abcdef")
    }

    @Test("A ScyllaDB release without a build has nothing more to report")
    func scyllaWithoutBuild() {
        let release = CassandraServerRelease(releaseVersion: "3.0.8", scyllaVersion: "2025.1.0")
        #expect(release.version == "2025.1.0")
        #expect(release.report == nil)
    }

    @Test("An unread or empty ScyllaDB row leaves the Cassandra-compatible release")
    func unreadScyllaRow() {
        let fallback = CassandraServerRelease(releaseVersion: "3.0.8", scyllaVersion: nil)
        #expect(CassandraServerRelease(releaseVersion: "3.0.8", scyllaVersion: "") == fallback)
        #expect(fallback.product == "Cassandra")
        #expect(fallback.version == "3.0.8")
        #expect(CassandraServerRelease(releaseVersion: nil, scyllaVersion: nil).version == nil)
    }
}
