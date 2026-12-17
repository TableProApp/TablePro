// A stand-in for the macOS app's relays: it binds its listening socket as LibSSH2TunnelFactory.bindListenSocket does,
// accepts as SSHListenerAcceptor does, with no peer check, and copies bytes to a server on this Mac. After each accept
// it asks for the peer's pid as a Unix socket would answer, only to report that a TCP socket does not. With `--spawn`
// it starts a client as its own child, as the app's core does.
//
// Usage: relay <server port> [--spawn <program> <args>...]
// Prints `listening <port>` once bound, `accepted <peer port> peerpid <answer>` per connection, and the child's exit.
// It lives at most 300 s and exits once its parent is gone, so a script killed midway leaves nothing running.

import Darwin
import Foundation

setvbuf(stdout, nil, _IOLBF, 0)
// SIGALRM's default action ends the process, so a relay its script lost still dies.
alarm(300)

let parent = getppid()
Thread.detachNewThread {
    while getppid() == parent {
        sleep(1)
    }
    exit(3)
}

let arguments = CommandLine.arguments
guard arguments.count >= 2, let serverPort = UInt16(arguments[1]) else {
    FileHandle.standardError.write(Data("usage: relay <server port> [--spawn <program> <args>...]\n".utf8))
    exit(2)
}

func loopback(_ port: UInt16) -> sockaddr_in {
    var address = sockaddr_in()
    address.sin_family = sa_family_t(AF_INET)
    address.sin_port = port.bigEndian
    address.sin_addr.s_addr = inet_addr("127.0.0.1")
    return address
}

let listenFD = socket(AF_INET, SOCK_STREAM, 0)
var reuse: Int32 = 1
setsockopt(listenFD, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
var bound = loopback(0)
let bindResult = withUnsafePointer(to: &bound) {
    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(listenFD, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
}
guard bindResult == 0, listen(listenFD, SOMAXCONN) == 0 else {
    print("bind failed: \(String(cString: strerror(errno)))")
    exit(2)
}
var named = sockaddr_in()
var namedLength = socklen_t(MemoryLayout<sockaddr_in>.size)
_ = withUnsafeMutablePointer(to: &named) {
    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(listenFD, $0, &namedLength) }
}
let relayPort = UInt16(bigEndian: named.sin_port)
print("listening \(relayPort)")

func peerPid(_ descriptor: Int32) -> String {
    var pid: pid_t = 0
    var length = socklen_t(MemoryLayout<pid_t>.size)
    guard getsockopt(descriptor, SOL_LOCAL, LOCAL_PEERPID, &pid, &length) == 0 else {
        return "refused: \(String(cString: strerror(errno)))"
    }
    return String(pid)
}

// A peer that closes while the other still sends would raise SIGPIPE, which ends the whole relay.
signal(SIGPIPE, SIG_IGN)

func pump(from source: Int32, to sink: Int32) {
    var buffer = [UInt8](repeating: 0, count: 16_384)
    copying: while true {
        let count = read(source, &buffer, buffer.count)
        if count <= 0 { break }
        var sent = 0
        while sent < count {
            let wrote = buffer[sent..<count].withUnsafeBytes { write(sink, $0.baseAddress, count - sent) }
            if wrote <= 0 { break copying }
            sent += wrote
        }
    }
    shutdown(sink, SHUT_WR)
}

Thread.detachNewThread {
    while true {
        let client = accept(listenFD, nil, nil)
        if client < 0 {
            usleep(10_000)
            continue
        }
        var peer = sockaddr_in()
        var peerLength = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &peer) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getpeername(client, $0, &peerLength) }
        }
        print("accepted \(UInt16(bigEndian: peer.sin_port)) peerpid \(peerPid(client))")
        let server = socket(AF_INET, SOCK_STREAM, 0)
        var target = loopback(serverPort)
        let connected = withUnsafePointer(to: &target) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(server, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard connected == 0 else {
            close(client)
            close(server)
            continue
        }
        // Both sockets close once both directions end, so a long run of clients keeps no descriptor.
        let pumps = DispatchGroup()
        for (source, sink) in [(client, server), (server, client)] {
            pumps.enter()
            Thread.detachNewThread {
                pump(from: source, to: sink)
                pumps.leave()
            }
        }
        pumps.notify(queue: .global()) {
            close(client)
            close(server)
        }
    }
}

if let spawnAt = arguments.firstIndex(of: "--spawn"), spawnAt + 1 < arguments.count {
    let child = Process()
    child.executableURL = URL(fileURLWithPath: arguments[spawnAt + 1])
    child.arguments = Array(arguments[(spawnAt + 2)...]).map { $0.replacingOccurrences(of: "{relay}", with: String(relayPort)) }
    child.standardInput = FileHandle.nullDevice
    try child.run()
    child.waitUntilExit()
    print("child exited \(child.terminationStatus)")
    exit(0)
}

// Runs until the script kills it, the alarm fires or its parent goes.
while true {
    sleep(60)
}
