import TableProNeo4jCore
import Testing

struct Neo4jServerReleaseTests {
    @Test("The agent's release is the version, and the agent is the report")
    func neo4j() {
        let release = Neo4jServerRelease(agent: "Neo4j/5.20.0")
        #expect(release.product == "Neo4j")
        #expect(release.version == "5.20.0")
        #expect(release.report == "Neo4j/5.20.0")
    }

    @Test("A calendar release reads as it is")
    func calendarRelease() {
        #expect(Neo4jServerRelease(agent: "Neo4j/2025.01.0").version == "2025.01.0")
    }

    @Test("Aura's build suffix is dropped from the version and kept in the report")
    func aura() {
        let release = Neo4jServerRelease(agent: "Neo4j/5.27-aura")
        #expect(release.version == "5.27")
        #expect(release.report == "Neo4j/5.27-aura")
    }

    @Test("Memgraph names the Bolt release it is compatible with, which is not its own")
    func memgraph() {
        let agent = "Neo4j/v5.11.0 compatible graph database server - Memgraph"
        let release = Neo4jServerRelease(agent: agent)
        #expect(release.product == "Memgraph")
        #expect(release.version == nil)
        #expect(release.report == agent)
    }

    @Test("Without an agent, or with one that is not Neo4j's form, there is no version")
    func unreadAgent() {
        let none = Neo4jServerRelease(agent: nil)
        #expect(none.product == "Neo4j")
        #expect(none.version == nil)
        #expect(none.report == nil)
        #expect(Neo4jServerRelease(agent: "").report == nil)
        #expect(Neo4jServerRelease(agent: "SomeGraph 1.0").version == nil)
    }
}
