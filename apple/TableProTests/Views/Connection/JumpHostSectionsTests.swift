//
//  JumpHostSectionsTests.swift
//  TableProTests
//

import Foundation
import TableProSSHConfig
import Testing

@testable import TablePro

struct JumpHostSectionsTests {
    private let hops = [
        SSHJumpHost(host: "a.example.com"),
        SSHJumpHost(host: "b.example.com"),
        SSHJumpHost(host: "c.example.com"),
    ]

    @Test("The fields show for one selected hop, and for none while several are selected")
    func editedHop() {
        #expect(JumpHostSelection.edited(in: hops, selection: [hops[1].id]).map(\.id) == [hops[1].id])
        #expect(JumpHostSelection.edited(in: hops, selection: [hops[0].id, hops[1].id]).isEmpty)
        #expect(JumpHostSelection.edited(in: hops, selection: []).isEmpty)
    }

    @Test("A list with hops opens on the first, keeps a selection that still exists and drops one that is gone")
    func settledSelection() {
        #expect(JumpHostSelection.settled([], in: hops.map(\.id)) == [hops[0].id])
        #expect(JumpHostSelection.settled([hops[2].id], in: hops.map(\.id)) == [hops[2].id])
        #expect(JumpHostSelection.settled([hops[2].id, UUID()], in: hops.map(\.id)) == [hops[2].id])
        #expect(JumpHostSelection.settled([UUID()], in: hops.map(\.id)) == [hops[0].id])
        #expect(JumpHostSelection.settled([UUID()], in: []).isEmpty)
    }

    @Test("A profile's hops move by the offsets a list reports, and offsets that are gone move nothing")
    func profileHopsMove() {
        var draft = SSHServerDraft()
        draft.jumpHosts = hops

        draft.moveJumpHosts(fromOffsets: IndexSet(integer: 0), toOffset: 3)
        #expect(draft.jumpHosts.map(\.host) == ["b.example.com", "c.example.com", "a.example.com"])

        draft.moveJumpHosts(fromOffsets: IndexSet(integer: 2), toOffset: 1)
        #expect(draft.jumpHosts.map(\.host) == ["b.example.com", "a.example.com", "c.example.com"])

        draft.moveJumpHosts(fromOffsets: IndexSet(integer: 5), toOffset: 0)
        #expect(draft.jumpHosts.map(\.host) == ["b.example.com", "a.example.com", "c.example.com"])

        draft.removeJumpHosts([hops[0].id, hops[2].id])
        #expect(draft.jumpHosts.map(\.host) == ["b.example.com"])
    }

    @Test("What a profile lacks names the hop by its number in the list")
    func profileNamesTheHopToFix() {
        var draft = SSHServerDraft()
        draft.host = "ssh.example.com"
        draft.jumpHosts = [hops[0], SSHJumpHost(), SSHJumpHost(host: "c.example.com", authMethod: .privateKey)]

        #expect(draft.validationIssues == [
            String(format: String(localized: "Enter the address of jump host %lld."), Int64(2)),
            String(format: String(localized: "Choose a key file for jump host %lld."), Int64(3)),
        ])
    }

    @Test("A hop reads as the address it dials, with a port only when it isn't 22, and as nothing without a host")
    func hopAddress() {
        #expect(SSHJumpHost(host: "a.example.com", username: "ops").address == "ops@a.example.com")
        #expect(SSHJumpHost(host: "a.example.com", port: 22).address == "a.example.com")
        #expect(SSHJumpHost(host: "a.example.com", port: 2_222).address == "a.example.com:2222")
        #expect(SSHJumpHost(port: 2_222, username: "ops").address.isEmpty)
    }
}
