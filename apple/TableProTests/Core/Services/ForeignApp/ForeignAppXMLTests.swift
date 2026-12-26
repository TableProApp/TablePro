//
//  ForeignAppXMLTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ForeignAppXMLTests {
    private static func nested(_ depth: Int) -> Data {
        Data((String(repeating: "<a>", count: depth) + String(repeating: "</a>", count: depth)).utf8)
    }

    @Test("A document is read to the limit and refused past it, before its release overflows the stack")
    func nestingLimit() throws {
        #expect(try ForeignAppXML.document(Self.nested(ForeignAppXML.maximumDepth)).rootElement()?.name == "a")
        for depth in [ForeignAppXML.maximumDepth + 1, 200_000] {
            #expect(throws: ForeignAppImportError.self) { try ForeignAppXML.document(Self.nested(depth)) }
        }
    }

    @Test("Nesting an entity expands to counts")
    func nestedEntity() {
        let deep = String(repeating: "<a>", count: 200) + String(repeating: "</a>", count: 200)
        let xml = "<!DOCTYPE a [<!ENTITY e \"\(deep)\">]><a>&e;</a>"
        #expect(throws: ForeignAppImportError.self) { try ForeignAppXML.document(Data(xml.utf8)) }
    }

    @Test("A document cut short is refused")
    func malformed() {
        #expect(throws: ForeignAppImportError.self) { try ForeignAppXML.document(Data("<a><b>".utf8)) }
    }
}
