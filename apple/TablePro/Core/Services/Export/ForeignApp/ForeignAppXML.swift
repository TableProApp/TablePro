//
//  ForeignAppXML.swift
//  TablePro
//

import Foundation

// Every importer's XML is another app's file, and releasing an XMLDocument recurses once per level, so a deep one
// overflows a pool thread's stack.
enum ForeignAppXML {
    static let maximumDepth = 64

    static func document(_ data: Data) throws -> XMLDocument {
        let nesting = NestingReader()
        let parser = XMLParser(data: data)
        parser.delegate = nesting
        guard parser.parse() else {
            throw ForeignAppImportError.parseError(
                nesting.isTooDeep ? String(localized: "The XML nests too deeply") : parser.parserError?.localizedDescription ?? ""
            )
        }
        do {
            return try XMLDocument(data: data, options: [.nodeLoadExternalEntitiesNever])
        } catch {
            throw ForeignAppImportError.parseError(error.localizedDescription)
        }
    }

    private final class NestingReader: NSObject, XMLParserDelegate {
        private var depth = 0
        private(set) var isTooDeep = false

        func parser(
            _ parser: XMLParser,
            didStartElement elementName: String,
            namespaceURI: String?,
            qualifiedName: String?,
            attributes: [String: String]
        ) {
            depth += 1
            if depth > ForeignAppXML.maximumDepth {
                isTooDeep = true
                parser.abortParsing()
            }
        }

        func parser(
            _ parser: XMLParser,
            didEndElement elementName: String,
            namespaceURI: String?,
            qualifiedName: String?
        ) {
            depth -= 1
        }
    }
}
