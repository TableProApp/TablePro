import Foundation
import Testing

@testable import TableProMySQLCore

struct MySQLServerReleaseTests {
    @Test("A banner reads as its leading major.minor.patch", arguments: [
        ("8.0.35", "8.0.35"),
        ("8.0.35-0ubuntu0.22.04.1", "8.0.35"),
        ("8.4.13-standard", "8.4.13"),
        ("8.0.36-28", "8.0.36"),
        ("10.11.6-MariaDB-0+deb12u1-log", "10.11.6"),
        ("11.4.2-MariaDB-log", "11.4.2"),
        ("5.5.5-10.6.16-MariaDB", "10.6.16"),
        ("8.0.mysql_aurora.3.05.2", "8.0")
    ])
    func bannerVersion(banner: String, expected: String) {
        #expect(MySQLServerRelease.version(fromBanner: banner) == expected)
    }

    @Test("A MySQL 5.5.5 banner is its own release")
    func mysql555() {
        #expect(MySQLServerRelease.version(fromBanner: "5.5.5") == "5.5.5")
    }

    @Test("A banner with no number names no release")
    func noNumber() {
        #expect(MySQLServerRelease.version(fromBanner: "") == nil)
        #expect(MySQLServerRelease.version(fromBanner: "MaxScale") == nil)
    }

    @Test("Databend's banner carries its own release after the MySQL one")
    func databendRelease() {
        let banner = "8.0.90-v1.2.881-ca29960f5c(rust-1.94.0-nightly-2026-04-17T02:30:29.281093406Z)"
        #expect(MySQLServerRelease.databendVersion(fromBanner: banner) == "1.2.881")
        #expect(MySQLServerRelease.databendVersion(fromBanner: "8.0.36") == nil)
        #expect(MySQLServerRelease.databendVersion(fromBanner: "8.0.36-28") == nil)
    }

    @Test("A fork's own version reads up to its build", arguments: [
        ("3.3.5-5f0b3d9", "3.3.5"),
        ("4.2.1.0 (r100000102023092807)", "4.2.1.0"),
        ("v1.2", nil)
    ])
    func leadingRelease(text: String, expected: String?) {
        #expect(MySQLServerRelease.release(in: Substring(text)) == expected)
    }
}
