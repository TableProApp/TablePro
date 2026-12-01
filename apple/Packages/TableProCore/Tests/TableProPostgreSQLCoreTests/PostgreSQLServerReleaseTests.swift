import Foundation
import Testing

@testable import TableProPostgreSQLCore

struct PostgreSQLServerReleaseTests {
    @Test("server_version reads up to the packager's suffix", arguments: [
        ("16.4 (Debian 16.4-1.pgdg120+1)", "16.4"),
        ("17.2", "17.2"),
        ("18beta1", "18beta1"),
        ("9.6.24 (Ubuntu 9.6.24-1.pgdg20.04+1)", "9.6.24"),
        ("  15.8  ", "15.8")
    ])
    func settingVersion(setting: String, expected: String) {
        #expect(PostgreSQLServerRelease.version(fromSetting: setting) == expected)
    }

    @Test("An empty server_version names no release")
    func emptySetting() {
        #expect(PostgreSQLServerRelease.version(fromSetting: " ") == nil)
    }

    @Test("Redshift's own build closes version(), not the 8.0.2 it forked from")
    func redshiftBuild() {
        let text = "PostgreSQL 8.0.2 on i686-pc-linux-gnu, compiled by GCC gcc (GCC) 3.4.2 20041017 (Red Hat 3.4.2-6.fc3), Redshift 1.0.77467"
        #expect(PostgreSQLServerRelease.redshiftVersion(fromVersionText: text) == "1.0.77467")
        #expect(PostgreSQLServerRelease.redshiftVersion(fromVersionText: "PostgreSQL 8.0.2 on i686-pc-linux-gnu") == nil)
    }

    @Test("CockroachDB's version() names its release after a v", arguments: [
        ("CockroachDB CCL v24.1.0 (aarch64-apple-darwin21.2, built 2024/05/15 13:58:33, go1.22.2)", "24.1.0"),
        ("CockroachDB OSS v23.2.1 (x86_64-pc-linux-gnu, built 2024/01/16 21:30:31, go1.21.5)", "23.2.1")
    ])
    func cockroachRelease(text: String, expected: String) {
        #expect(PostgreSQLServerRelease.cockroachVersion(fromVersionText: text) == expected)
    }

    @Test("A version() that is not CockroachDB's names no CockroachDB release")
    func notCockroach() {
        #expect(PostgreSQLServerRelease.cockroachVersion(fromVersionText: "PostgreSQL 16.4 on aarch64, v8 build") == nil)
    }

    @Test("KingbaseES names its own build in version()")
    func kingbaseRelease() {
        let text = "KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, compiled by gcc (GCC) 4.8.5 20150623, 64-bit"
        #expect(PostgreSQLServerRelease.kingbaseVersion(fromVersionText: text) == "V008R006C008B0014")
        #expect(PostgreSQLServerRelease.kingbaseVersion(fromVersionText: "PostgreSQL 12.1 on x86_64") == nil)
    }
}
