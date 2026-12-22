import TableProMySQLCore
import Testing

struct MySQLHostArgumentTests {
    @Test(
        "A host name or an address reaches Connector/C as it is",
        arguments: ["db.internal", "localhost", "127.0.0.1", "::1", "fe80::1%en0", "[2001:db8::1]", "xn--mnchen-3ya.example", ""]
    )
    func namesAndAddressesPass(host: String) {
        #expect(!MySQLHostArgument.isConnectionString(host))
    }

    @Test(
        "A host Connector/C would read as a connection string or a connection plugin is refused",
        arguments: [
            "host=db.internal;init-command=SHUTDOWN;local-infile=1",
            "host=db.internal;init-command=DROP/**/DATABASE/**/app;ssl-verify-server-cert=0",
            "db.internal;",
            "host=db.internal",
            "aurora://db.internal",
            "/tmp/mysql.sock"
        ]
    )
    func connectionStringsAreRefused(host: String) {
        #expect(MySQLHostArgument.isConnectionString(host))
    }
}
