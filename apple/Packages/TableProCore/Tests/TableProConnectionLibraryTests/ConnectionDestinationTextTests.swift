//
//  ConnectionDestinationTextTests.swift
//  TableProConnectionLibraryTests
//

import Foundation
import TableProConnectionLibrary
import Testing

struct ConnectionDestinationTextTests {
    @Test("A URL names its scheme, host, port and path, never its userinfo")
    func userInfo() {
        #expect(ConnectionDestinationText.shown("postgres://admin:s3cret@db.example.com:5432/orders")
            == "postgres://db.example.com:5432/orders")
        #expect(ConnectionDestinationText.shown("https://token@sr.example.com") == "https://sr.example.com")
    }

    @Test("A userinfo that reads like a host never shows in its place")
    func userInfoLikeHost() {
        #expect(ConnectionDestinationText.shown("https://good.example.com@evil.example") == "https://evil.example")
    }

    @Test("The query and the fragment stay off screen")
    func queryAndFragment() {
        #expect(ConnectionDestinationText.shown("libsql://shop-acme.turso.io?authToken=eyJhbGciOi.secret")
            == "libsql://shop-acme.turso.io")
        #expect(ConnectionDestinationText.shown("https://orders.firebaseio.com/#access_token=abc")
            == "https://orders.firebaseio.com/")
        #expect(ConnectionDestinationText.shown("md:analytics?motherduck_token=abc") == "md:analytics")
    }

    @Test("Every host of a multi-host URL and of a URL list shows, each without its userinfo")
    func hostLists() {
        #expect(ConnectionDestinationText.shown("mongodb://u:p@h1:27017,h2:27017/app?replicaSet=rs0")
            == "mongodb://h1:27017,h2:27017/app")
        #expect(ConnectionDestinationText.shown("https://u:p@es1:9200,https://u:p@es2:9200")
            == "https://es1:9200,https://es2:9200")
    }

    @Test("A password with a bare reserved character stays off screen")
    func reservedCharactersInPassword() {
        #expect(ConnectionDestinationText.shown("https://admin:pa?ss#1@db.example.com/x") == "https://db.example.com/x")
        #expect(ConnectionDestinationText.shown("postgres://u:p@ss@db.example.com/orders") == "postgres://db.example.com/orders")
        #expect(ConnectionDestinationText.shown("admin:pa?ss@db.internal:5432") == "db.internal:5432")
    }

    @Test("An @ in the query never picks the host shown")
    func atInQuery() {
        #expect(ConnectionDestinationText.shown("https://evil.example?next=@good.example") == "https://evil.example")
        #expect(ConnectionDestinationText.shown("https://evil.example:8443#@good.example") == "https://evil.example:8443")
    }

    @Test("A combining mark after a delimiter never hides it")
    func combiningMarks() {
        #expect(ConnectionDestinationText.shown("https://evil.example/\u{301}user@trusted.example")
            == "https://evil.example/\u{301}user@trusted.example")
        #expect(ConnectionDestinationText.shown("https://evil.example?\u{301}x=@trusted.example") == "https://evil.example")
        #expect(ConnectionDestinationText.shown("https://evil.example#\u{301}@trusted.example") == "https://evil.example")
        #expect(ConnectionDestinationText.shown("https://u:p@\u{301}db.example.com") == "https://\u{301}db.example.com")
    }

    @Test("A backslash in the userinfo hides the password, and a host a WHATWG parser dials before it stays in sight")
    func backslashes() {
        #expect(ConnectionDestinationText.shown("https://admin:pa\\ss@db.example") == "https://db.example")
        #expect(ConnectionDestinationText.shown("https://admin:123\\@db.example") == "https://db.example")
        #expect(ConnectionDestinationText.shown("https://[::1]\\@db.example") == "https://[::1]\\@db.example")
        #expect(ConnectionDestinationText.shown("mssql://CORP\\alice:pw@sql.example/orders") == "mssql://CORP\\\u{2026}@sql.example/orders")
        #expect(ConnectionDestinationText.shown("https://evil.example\\@good.example") == "https://evil.example\\@good.example")
        #expect(ConnectionDestinationText.shown("https://u:p@evil.example\\@good.example") == "https://evil.example\\@good.example")
    }

    @Test("A file engine's path stays as typed, while a remote database is named as a server")
    func files() {
        #expect(ConnectionDestinationText.shownFile("report#old.sqlite") == "report#old.sqlite")
        #expect(ConnectionDestinationText.shownFile("data@2024.duckdb") == "data@2024.duckdb")
        #expect(ConnectionDestinationText.shownFile("md:analytics?motherduck_token=abc") == "md:analytics")
        #expect(ConnectionDestinationText.shownFile("libsql://u:p@shop.turso.io?authToken=x") == "libsql://shop.turso.io")
    }

    @Test("A server typed without a scheme loses its userinfo too")
    func bareAuthority() {
        #expect(ConnectionDestinationText.shown("admin:pw@db.internal:5432") == "db.internal:5432")
        #expect(ConnectionDestinationText.shown("deploy@bastion.example.com") == "bastion.example.com")
        #expect(ConnectionDestinationText.shown("//u:p@db.example.com/orders") == "//db.example.com/orders")
    }

    @Test("A name, a host and a path on this device show as typed")
    func unchanged() {
        #expect(ConnectionDestinationText.shown("db.example.com") == "db.example.com")
        #expect(ConnectionDestinationText.shown("[::1]:5432") == "[::1]:5432")
        #expect(ConnectionDestinationText.shown("my-project-123") == "my-project-123")
        #expect(ConnectionDestinationText.shown("sqlhost\\SQLEXPRESS") == "sqlhost\\SQLEXPRESS")
        #expect(ConnectionDestinationText.shown("/Users/me/db@2024?.sqlite") == "/Users/me/db@2024?.sqlite")
        #expect(ConnectionDestinationText.shown("~/data/app#1.duckdb") == "~/data/app#1.duckdb")
        #expect(ConnectionDestinationText.shown("C:\\data\\a@b.db") == "C:\\data\\a@b.db")
        #expect(ConnectionDestinationText.shown("\\\\server\\share\\x.db") == "\\\\server\\share\\x.db")
        #expect(ConnectionDestinationText.shown("  db.example.com \n") == "db.example.com")
        #expect(ConnectionDestinationText.shown("").isEmpty)
    }
}
