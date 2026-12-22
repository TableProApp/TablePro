import TableProCassandraCore
import Testing

struct CassandraContactPointsTests {
    @Test(
        "Contact points that are all addresses hold no host name",
        arguments: ["10.0.0.5", "::1", "2001:db8::10", "10.0.0.5,10.0.0.6", " 10.0.0.5 ,\t2001:db8::10", "10.0.0.5,,", ""]
    )
    func addressesHoldNoHostName(contactPoints: String) {
        #expect(CassandraContactPoints.firstHostName(in: contactPoints) == nil)
    }

    @Test(
        "A name is a host name, whatever it looks like",
        arguments: ["cassandra.corp.test", "localhost", "10.0.0.5.corp.test", "[::1]"]
    )
    func namesAreHostNames(name: String) {
        #expect(CassandraContactPoints.firstHostName(in: name) == name)
    }

    @Test("One name among addresses is found")
    func nameAmongAddresses() {
        #expect(CassandraContactPoints.firstHostName(in: "10.0.0.5, node2.corp.test ,10.0.0.7") == "node2.corp.test")
    }

    @Test("Padding the driver does not trim leaves an address a name")
    func unicodeSpaceIsNotTrimmed() {
        #expect(CassandraContactPoints.firstHostName(in: "\u{A0}10.0.0.5") == "\u{A0}10.0.0.5")
    }
}
