//
//  ConnectionEngineCatalogTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ConnectionEngineCatalogTests {
    private static func engine(
        _ name: String,
        _ category: DatabaseCategory,
        file: Bool = false,
        detail: String? = nil,
        needsInstall: Bool = false
    ) -> ConnectionEngine {
        ConnectionEngine(
            type: DatabaseType(rawValue: name),
            name: name,
            detail: detail,
            category: category,
            opensLocalFile: file,
            needsInstall: needsInstall
        )
    }

    private static let sample = ConnectionEngineCatalog(engines: [
        engine("PostgreSQL", .relational, detail: "Advanced object-relational SQL"),
        engine("MySQL", .relational, detail: "Most popular open-source SQL database"),
        engine("SQLite", .relational, file: true, detail: "Embedded zero-config SQL database"),
        engine("DuckDB", .analytical, file: true, detail: "Embedded and remote analytical SQL"),
        engine("Turso", .cloud, file: true, detail: "Hosted libSQL over HTTP"),
        engine("Snowflake", .analytical, detail: "Cloud data warehouse"),
        engine("Redis", .keyValue, detail: "In-memory data store and cache"),
        engine("MongoDB", .document, detail: "JSON-style document database"),
        engine("Cassandra", .wideColumn, detail: "Distributed wide-column store"),
        engine("Kafka", .streaming, detail: "Event streaming platform"),
        engine("etcd", .coordination),
        engine("Neo4j", .other, detail: "Graph database queried with Cypher")
    ])

    private static func section(of name: String, in groups: [ConnectionEngineCatalog.Group]) -> ConnectionEngineSection? {
        groups.first { group in group.engines.contains { $0.name == name } }?.section
    }

    @Test("every engine the registry knows is listed exactly once")
    func registryEnginesAppearOnce() {
        let types = DatabaseType.allKnownTypes
        let catalog = ConnectionEngineCatalog(engines: types.map(ConnectionEngine.init(type:)))
        let listed = catalog.groups(matching: "").flatMap(\.engines).map(\.type)

        #expect(listed.count == Set(types).count)
        #expect(Set(listed) == Set(types))
    }

    @Test("a type handed in twice is listed once")
    func duplicateInputListsOnce() {
        let catalog = ConnectionEngineCatalog(engines: [
            Self.engine("SQLite", .relational, file: true),
            Self.engine("SQLite", .relational, file: false)
        ])
        let listed = catalog.groups(matching: "").flatMap(\.engines)

        #expect(listed.count == 1)
        #expect(listed.first?.opensLocalFile == true, "The first entry for a type wins")
    }

    @Test("SQLite opens a file, so it is under Files and nowhere else")
    func sqliteIsUnderFilesOnly() {
        let groups = ConnectionEngineCatalog(engines: [ConnectionEngine(type: .sqlite)]).groups(matching: "")

        #expect(groups.map(\.section) == [.files])
        #expect(groups.flatMap(\.engines).map(\.type) == [.sqlite])
    }

    @Test("sections come from the category, with file engines under Files")
    func sectionsFollowTheMetadata() {
        let groups = Self.sample.groups(matching: "")

        #expect(Self.section(of: "PostgreSQL", in: groups) == .relational)
        #expect(Self.section(of: "SQLite", in: groups) == .files)
        #expect(Self.section(of: "DuckDB", in: groups) == .files)
        #expect(Self.section(of: "Snowflake", in: groups) == .analytics)
        #expect(Self.section(of: "Redis", in: groups) == .keyValueAndDocument)
        #expect(Self.section(of: "MongoDB", in: groups) == .keyValueAndDocument)
        #expect(Self.section(of: "Cassandra", in: groups) == .keyValueAndDocument)
        #expect(Self.section(of: "Kafka", in: groups) == .other)
        #expect(Self.section(of: "etcd", in: groups) == .other)
        #expect(Self.section(of: "Neo4j", in: groups) == .other)
    }

    @Test("a cloud service that can also open a local file stays under Cloud")
    func cloudWinsOverFiles() {
        #expect(Self.section(of: "Turso", in: Self.sample.groups(matching: "")) == .cloud)
    }

    @Test("with no query the sections keep their fixed order and engines sort by name")
    func unfilteredOrder() {
        let groups = Self.sample.groups(matching: "")

        #expect(groups.map(\.section) == [.relational, .files, .cloud, .analytics, .keyValueAndDocument, .other])
        #expect(groups.first?.engines.map(\.name) == ["MySQL", "PostgreSQL"])
        #expect(groups.last?.engines.map(\.name) == ["etcd", "Kafka", "Neo4j"])
    }

    @Test("within a section the engines that work now come before the ones that need an install")
    func readyEnginesComeFirst() {
        let catalog = ConnectionEngineCatalog(engines: [
            Self.engine("Dameng", .relational, needsInstall: true),
            Self.engine("MySQL", .relational),
            Self.engine("KingbaseES", .relational, needsInstall: true),
            Self.engine("CockroachDB", .relational),
            Self.engine("SQLite", .relational, file: true),
            Self.engine("DuckDB", .analytical, file: true, needsInstall: true)
        ])
        let groups = catalog.groups(matching: "")

        #expect(groups.first?.engines.map(\.name) == ["CockroachDB", "MySQL", "Dameng", "KingbaseES"])
        let files = groups.first { $0.section == .files }?.engines.map(\.name)
        #expect(files == ["SQLite", "DuckDB"])
    }

    @Test("while searching a closer name still wins over a driver that is ready")
    func rankBeatsInstallState() {
        let catalog = ConnectionEngineCatalog(engines: [
            Self.engine("Kingbase", .relational, needsInstall: true),
            Self.engine("KingbaseES Cloud", .relational)
        ])

        let names = catalog.groups(matching: "kingbase").flatMap(\.engines).map(\.name)
        #expect(names == ["Kingbase", "KingbaseES Cloud"])
    }

    @Test("the PostgreSQL and SQLite taglines say what each is in plain words")
    func beginnerTaglines() {
        #expect(ConnectionEngine(type: .postgresql).detail == String(localized: "Open-source SQL database server"))
        #expect(ConnectionEngine(type: .sqlite).detail == String(localized: "Database in one file, no server needed"))
    }

    @Test("the section holding the best name match leads while searching")
    func bestMatchSectionLeads() {
        let groups = Self.sample.groups(matching: "duck")

        #expect(groups.first?.section == .files)
        #expect(groups.first?.engines.first?.name == "DuckDB")
    }

    @Test("a query matches the detail line and the section title as well as the name")
    func detailAndSectionMatch() {
        let byDetail = Self.sample.groups(matching: "warehouse").flatMap(\.engines).map(\.name)
        #expect(byDetail == ["Snowflake"])

        let bySection = Self.sample.groups(matching: ConnectionEngineSection.files.title).flatMap(\.engines).map(\.name)
        #expect(Set(bySection) == ["SQLite", "DuckDB"])
    }

    @Test("a query matching nothing leaves no sections")
    func noMatchLeavesNothing() {
        #expect(Self.sample.groups(matching: "no engine is called this").isEmpty)
    }

    @Test("Return is armed by a name match, never by a detail hit among several")
    func bestMatchNeedsANameHit() {
        #expect(Self.sample.bestMatch(for: "postgres") == DatabaseType(rawValue: "PostgreSQL"))
        #expect(Self.sample.bestMatch(for: "embedded") == nil, "SQLite and DuckDB both say Embedded")
        #expect(Self.sample.bestMatch(for: "cypher") == DatabaseType(rawValue: "Neo4j"), "A sole result is unambiguous")
        #expect(Self.sample.bestMatch(for: "   ") == nil)
    }

    @Test("an engine the catalog lacks is named by its raw value")
    func unknownEngineName() {
        #expect(Self.sample.name(for: DatabaseType(rawValue: "Nothing")) == "Nothing")
        #expect(Self.sample.name(for: DatabaseType(rawValue: "MongoDB")) == "MongoDB")
    }
}

struct ConnectionURLDetectionTests {
    @Test("a PostgreSQL URL is detected through the import parser")
    func detectsAPostgreSQLURL() {
        let parsed = ConnectionURLDetection.detect(in: "postgresql://ada@db.example.com:5432/billing")

        #expect(parsed?.type == .postgresql)
        #expect(parsed?.host == "db.example.com")
        #expect(parsed?.database == "billing")
    }

    @Test("the first line with text is the URL")
    func takesTheFirstLine() {
        let parsed = ConnectionURLDetection.detect(in: "\n  mysql://root@localhost/shop  \nsecond line")

        #expect(parsed?.type == .mysql)
    }

    @Test("a word or a sentence is a search, not a URL")
    func plainTextIsNotAURL() {
        #expect(ConnectionURLDetection.detect(in: "postgres") == nil)
        #expect(ConnectionURLDetection.detect(in: "") == nil)
        #expect(ConnectionURLDetection.detect(in: "copy postgresql://host/db here") == nil)
    }

    @Test("a scheme no engine claims is not detected")
    func unknownSchemeIsNotDetected() {
        #expect(ConnectionURLDetection.detect(in: "https://example.com/page") == nil)
    }

    @Test("the parser only sees the trimmed first line")
    func parserSeesTheTrimmedLine() {
        var seen: [String] = []
        _ = ConnectionURLDetection.detect(in: "  redis://cache:6379  \n") { text in
            seen.append(text)
            return .failure(.invalidURL)
        }

        #expect(seen == ["redis://cache:6379"])
    }
}
