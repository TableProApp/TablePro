import TableProCoreTypes
import Testing

@Suite("Server instance name")
struct ServerInstanceNameTests {
    @Test("The instance is what follows the first backslash", arguments: [
        ("sql01\\SALES", "sql01", "SALES"),
        (" sql01 \\ SALES ", "sql01", "SALES"),
        ("sql01", "sql01", nil),
        ("[::1]\\SALES", "::1", "SALES"),
        (".\\SALES", "localhost", "SALES"),
        ("(local)", "localhost", nil),
        ("sql01\\", "sql01", "")
    ] as [(String, String, String?)])
    func splits(text: String, host: String, instance: String?) {
        let name = ServerInstanceName(text)
        #expect(name.host == host)
        #expect(name.instance == instance)
    }

    @Test("Only the default port leaves an instance to find")
    func instanceToFind() {
        let name = ServerInstanceName("sql01\\SALES")
        #expect(name.instanceToFind(port: 1_433) == "SALES")
        #expect(name.instanceToFind(port: 0) == "SALES")
        #expect(name.instanceToFind(port: 1_500) == nil)
        #expect(ServerInstanceName("sql01\\MSSQLServer").instanceToFind(port: 1_433) == nil)
    }
}
