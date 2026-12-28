import Darwin
import Foundation
@testable import TableProMSSQLCore
import Testing

// Answers the nth request with the nth list of datagrams, on a loopback port of its own.
private final class FakeBrowser: @unchecked Sendable {
    let port: UInt16
    private let socket: Int32
    private let lock = NSLock()
    private var requests: [[UInt8]] = []

    var asked: [[UInt8]] { lock.withLock { requests } }

    init(ipv6: Bool = false, fromStranger: Bool = false, answers: [[[UInt8]]]) throws {
        let family = ipv6 ? AF_INET6 : AF_INET
        socket = Self.bound(family)
        port = try #require(Self.port(of: socket))
        var timeout = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(socket, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        let sender = fromStranger ? Self.bound(family) : socket
        Thread.detachNewThread { [self] in
            for datagrams in answers {
                var request = [UInt8](repeating: 0, count: 64)
                var client = sockaddr_storage()
                var length = socklen_t(MemoryLayout<sockaddr_storage>.size)
                let count = withUnsafeMutablePointer(to: &client) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        recvfrom(socket, &request, request.count, 0, $0, &length)
                    }
                }
                guard count > 0 else { return }
                lock.withLock { requests.append(Array(request.prefix(count))) }
                for datagram in datagrams {
                    withUnsafePointer(to: &client) {
                        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                            _ = sendto(sender, datagram, datagram.count, 0, $0, length)
                        }
                    }
                }
            }
        }
    }

    deinit { close(socket) }

    private static func bound(_ family: Int32) -> Int32 {
        let socket = Darwin.socket(family, SOCK_DGRAM, 0)
        if family == AF_INET6 {
            var address = sockaddr_in6()
            address.sin6_family = sa_family_t(AF_INET6)
            address.sin6_addr = in6addr_loopback
            bindTo(&address, socket)
        } else {
            var address = sockaddr_in()
            address.sin_family = sa_family_t(AF_INET)
            address.sin_addr.s_addr = inet_addr("127.0.0.1")
            bindTo(&address, socket)
        }
        return socket
    }

    private static func bindTo<Address>(_ address: inout Address, _ socket: Int32) {
        withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                _ = bind(socket, $0, socklen_t(MemoryLayout<Address>.size))
            }
        }
    }

    private static func port(of socket: Int32) -> UInt16? {
        var address = sockaddr_in6()
        var length = socklen_t(MemoryLayout<sockaddr_in6>.size)
        let named = withUnsafeMutablePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(socket, $0, &length) }
        }
        // The port sits at the same offset for both families.
        return named == 0 ? UInt16(bigEndian: address.sin6_port) : nil
    }
}

@Suite("SQL Server Browser")
struct MSSQLBrowserTests {
    private static let sales = "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0.1000.6;tcp;51433;;"

    private static func answer(_ data: String) -> [UInt8] {
        let bytes = Array(data.utf8)
        return [0x05, UInt8(bytes.count & 0xFF), UInt8(bytes.count >> 8)] + bytes
    }

    private func read(_ data: String) -> MSSQLBrowserAnswer? {
        MSSQLBrowserAnswer(datagram: Self.answer(data), instance: "SALES")
    }

    private func find(_ host: String, port: Int = 1_433, through browser: UInt16) async throws -> (host: String, port: Int) {
        try await MSSQLBrowser(port: browser, waitMilliseconds: 100)
            .endpoint(host: host, port: port, withinMilliseconds: 10_000)
    }

    @Test("The port is read among the protocols in any order")
    func readsPort() {
        #expect(read(Self.sales) == .port(51_433))
        #expect(read(#"ServerName;SQL01;InstanceName;sales;IsClustered;No;Version;9.00;np;\\SQL01\pipe\sql;tcp;1433;;"#) == .port(1_433))
        #expect(read("ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;;") == .noTCP)
    }

    @Test("An answer about another instance or outside the grammar is refused", arguments: [
        "ServerName;SQL01;InstanceName;OTHER;IsClustered;No;Version;16.0;tcp;1433;;",
        "ServerName;SQL01;Instance;SALES;IsClustered;No;Version;16.0;tcp;1433;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;1433",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;0;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;65536;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;+1433;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;evil.example,1433;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;tcp;1433;tcp;1434;;",
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;udp;1433;;",
        sales + sales,
        "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;np;" + String(repeating: "A", count: 1_024) + ";;",
        ""
    ])
    func refusesOtherAnswers(data: String) {
        #expect(read(data) == nil)
    }

    @Test("A header that does not match its data is refused")
    func refusesHeader() {
        let good = Self.answer(Self.sales)
        var wrongKind = good
        wrongKind[0] = 0x04
        var wrongSize = good
        wrongSize[1] += 1
        for datagram in [wrongKind, wrongSize, good + [0x78], Array(good.dropLast()), [0x05], []] {
            #expect(MSSQLBrowserAnswer(datagram: datagram, instance: "SALES") == nil)
        }
    }

    @Test("A named instance is dialed at the port Browser gives, on the host the user named")
    func findsPort() async throws {
        let browser = try FakeBrowser(answers: [[Self.answer(Self.sales)]])
        let found = try await find("127.0.0.1\\SALES", through: browser.port)
        #expect(found.host == "127.0.0.1")
        #expect(found.port == 51_433)
        #expect(browser.asked == [[0x04] + Array("SALES".utf8) + [0x00]])
    }

    @Test("Browser is asked over IPv6")
    func findsPortOverIPv6() async throws {
        let browser = try FakeBrowser(ipv6: true, answers: [[Self.answer(Self.sales)]])
        let found = try await find("[::1]\\SALES", through: browser.port)
        #expect(found.host == "::1")
        #expect(found.port == 51_433)
    }

    @Test("A port of its own skips the lookup, and so does a host with no instance")
    func explicitPort() async throws {
        let browser = try FakeBrowser(answers: [[Self.answer(Self.sales)]])
        let given = try await find("127.0.0.1\\SALES", port: 1_500, through: browser.port)
        #expect(given.host == "127.0.0.1")
        #expect(given.port == 1_500)
        let plain = try await find("127.0.0.1", through: browser.port)
        #expect(plain.port == 1_433)
        #expect(browser.asked.isEmpty)
    }

    @Test("A lost or malformed answer is asked for again")
    func asksAgain() async throws {
        let junk = [[0x05], Self.answer(Self.sales.replacingOccurrences(of: "SALES", with: "OTHER")), [UInt8](repeating: 5, count: 4_000)]
        let browser = try FakeBrowser(answers: [[], junk, [Self.answer(Self.sales)]])
        #expect(try await find("127.0.0.1\\SALES", through: browser.port).port == 51_433)
        #expect(browser.asked.count == 3)
    }

    @Test("Silence and an answer from another port both end as no answer")
    func noAnswer() async throws {
        let expected = MSSQLInstanceLookupError.noAnswer(host: "127.0.0.1", instance: "SALES")
        let silent = try FakeBrowser(answers: [[], [], []])
        await #expect(throws: expected) { try await find("127.0.0.1\\SALES", through: silent.port) }
        #expect(silent.asked.count == MSSQLBrowser.tries)
        let good = [Self.answer(Self.sales)]
        let stranger = try FakeBrowser(fromStranger: true, answers: [good, good, good])
        await #expect(throws: expected) { try await find("127.0.0.1\\SALES", through: stranger.port) }
    }

    @Test("An instance with TCP/IP off says so")
    func tcpDisabled() async throws {
        let data = Self.answer("ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0;;")
        let browser = try FakeBrowser(answers: [[data]])
        await #expect(throws: MSSQLInstanceLookupError.tcpDisabled(host: "127.0.0.1", instance: "SALES")) {
            try await find("127.0.0.1\\SALES", through: browser.port)
        }
    }

    @Test("A cancel ends the lookup without waiting for it")
    func cancels() async throws {
        let silent = try FakeBrowser(answers: [[], [], []])
        // Longer than the whole lookup may take, so a cancel that comes late on a busy machine never sees a second ask.
        let browser = MSSQLBrowser(port: silent.port, waitMilliseconds: 10_000)
        let lookup = Task { try await browser.endpoint(host: "127.0.0.1\\SALES", port: 1_433, withinMilliseconds: 10_000).port }
        while silent.asked.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        lookup.cancel()
        await #expect(throws: CancellationError.self) { try await lookup.value }
        #expect(silent.asked.count == 1)
    }

    @Test("A name Browser cannot be asked for is refused", arguments: ["", "A;B", "SÅLES", "A\\B", "A B", String(repeating: "A", count: 33)])
    func invalidName(instance: String) async {
        await #expect(throws: MSSQLInstanceLookupError.invalidName) {
            try await find("127.0.0.1\\" + instance, through: 1)
        }
    }

    @Test("The tries fit the lookup's timeout")
    func triesFit() {
        #expect(MSSQLBrowser.tries * MSSQLBrowser.standard.waitMilliseconds < MSSQLBrowser.timeoutMilliseconds)
    }
}
