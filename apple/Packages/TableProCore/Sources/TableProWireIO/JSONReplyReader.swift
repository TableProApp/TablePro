import Foundation

// Shortens a JSON reply as it arrives. What it keeps is the same document with its row arrays ended after the row that
// crosses the limit, so the decoder that reads a whole reply reads this one too. It copies bytes and decodes nothing
// but the rows it measures; a reply that is not JSON comes out as it went in, for that decoder to refuse.
public struct JSONReplyReader {
    private struct Container {
        let isObject: Bool
        let isRowArray: Bool
        // The paths of `rowArrays` that lead here.
        let paths: [Int]
        let start: Int
        var expectsKey: Bool
        var key: [UInt8] = []
    }

    private enum StringRole {
        case key
        case value
    }

    // Nothing after this point is needed.
    public private(set) var isFinished = false
    public private(set) var isCut = false
    public private(set) var rows = 0
    public private(set) var bytes = 0

    private let limit: JSONReplyLimit
    private let steps: [[(name: [UInt8]?, isElement: Bool)]]
    private var output: [UInt8] = []
    private var containers: [Container] = []

    private var string: StringRole?
    private var isEscaped = false

    // A row being read, and how many containers it has open.
    private var isInRow = false
    private var rowStart = 0
    private var rowDepth = 0
    private var rowIsScalar = false
    private var sharedBytes = 0
    // The comma after a row and what follows it, held until another row does, so a dropped row leaves none behind.
    private var separator: [UInt8] = []

    public init(_ limit: JSONReplyLimit) {
        self.limit = limit
        steps = limit.rowArrays.map { path in
            path.map { step in
                switch step {
                case .member(let name): (Array(name.utf8), false)
                case .anyElement: (nil, true)
                }
            }
        }
    }

    public mutating func read(_ chunk: some Sequence<UInt8>) {
        for byte in chunk {
            if isFinished { return }
            take(byte)
        }
    }

    public mutating func read(_ byte: UInt8) {
        if !isFinished { take(byte) }
    }

    public func reply() -> LimitedJSONReply {
        LimitedJSONReply(body: isFinished ? closed() : Data(output), isCut: isCut, rows: rows, bytes: bytes)
    }

    // MARK: - Rows

    private mutating func take(_ byte: UInt8) {
        if isInRow, takeInRow(byte) { return }
        guard !isFinished else { return }
        takeOutsideRows(byte)
    }

    // False for the byte after a number or literal, which ends the row and belongs to the array.
    private mutating func takeInRow(_ byte: UInt8) -> Bool {
        if string != nil {
            keep(byte)
            if endsString(byte), rowDepth == 0 { endRow() }
            return true
        }
        if rowIsScalar {
            guard Self.isDelimiter(byte) else {
                keep(byte)
                return true
            }
            endRow()
            return false
        }
        keep(byte)
        switch byte {
        case Self.quote:
            string = .value
        case Self.openObject, Self.openArray:
            rowDepth += 1
        case Self.closeObject, Self.closeArray:
            rowDepth -= 1
            if rowDepth == 0 { endRow() }
        default:
            break
        }
        return true
    }

    private mutating func startRow(_ byte: UInt8) {
        endSeparator()
        isInRow = true
        rowStart = output.count
        rowDepth = 0
        rowIsScalar = byte != Self.quote && byte != Self.openObject && byte != Self.openArray
        _ = takeInRow(byte)
    }

    private mutating func endRow() {
        isInRow = false
        rowIsScalar = false
        guard !isCut, let size = limit.rowBytes(Data(output[rowStart...])) else { return }
        rows += 1
        bytes += max(0, size) + sharedBytes
        guard bytes > limit.maximumBytes || rows >= limit.maximumRows else { return }
        isCut = true
        isFinished = limit.isEnough(closed())
    }

    private mutating func keep(_ byte: UInt8) {
        if isCut, isInRow || containers.last?.isRowArray == true { return }
        output.append(byte)
    }

    private mutating func endSeparator() {
        if !isCut { output += separator }
        separator.removeAll(keepingCapacity: true)
    }

    // The reply so far with every open container ended. Only between two rows, where that is valid JSON.
    private func closed(from depth: Int = 0) -> Data {
        guard depth < containers.count else { return Data(output) }
        var body = Data(output[containers[depth].start...])
        for container in containers[depth...].reversed() {
            body.append(container.isObject ? Self.closeObject : Self.closeArray)
        }
        return body
    }

    // MARK: - Outside rows

    private mutating func takeOutsideRows(_ byte: UInt8) {
        if let role = string {
            output.append(byte)
            if !endsString(byte), role == .key, let last = containers.indices.last, !containers[last].paths.isEmpty {
                containers[last].key.append(byte)
            }
            return
        }
        switch byte {
        case Self.space, Self.tab, Self.newline, Self.carriageReturn:
            if separator.isEmpty { keep(byte) } else { separator.append(byte) }
        case Self.comma:
            takeComma()
        case Self.colon:
            output.append(byte)
        case Self.closeObject, Self.closeArray:
            endSeparator()
            _ = containers.popLast()
            output.append(byte)
        case Self.quote where containers.last?.expectsKey == true:
            if let last = containers.indices.last {
                containers[last].expectsKey = false
                containers[last].key.removeAll(keepingCapacity: true)
            }
            string = .key
            output.append(byte)
        default:
            takeValueStart(byte)
        }
    }

    private mutating func takeComma() {
        guard let last = containers.indices.last else {
            output.append(Self.comma)
            return
        }
        if containers[last].isRowArray {
            if !isCut { separator.append(Self.comma) }
            return
        }
        if containers[last].isObject { containers[last].expectsKey = true }
        output.append(Self.comma)
    }

    // The first byte of a value, or a later byte of a number or a literal.
    private mutating func takeValueStart(_ byte: UInt8) {
        if containers.last?.isRowArray == true {
            startRow(byte)
            return
        }
        output.append(byte)
        switch byte {
        case Self.quote:
            string = .value
        case Self.openObject, Self.openArray:
            open(isObject: byte == Self.openObject)
        default:
            break
        }
    }

    private mutating func open(isObject: Bool) {
        let depth = containers.count
        let paths: [Int]
        if let parent = containers.last {
            paths = parent.paths.filter { index in
                guard steps[index].count >= depth else { return false }
                let step = steps[index][depth - 1]
                return parent.isObject ? step.name == parent.key : step.isElement
            }
        } else {
            paths = Array(steps.indices)
        }
        let isRowArray = !isObject && paths.contains { steps[$0].count == depth }
        containers.append(Container(
            isObject: isObject,
            isRowArray: isRowArray,
            paths: paths,
            start: output.count - 1,
            expectsKey: isObject
        ))
        if isRowArray, !isCut {
            sharedBytes = depth > 0 ? max(0, limit.sharedBytes(closed(from: depth - 1))) : 0
        }
    }

    private mutating func endsString(_ byte: UInt8) -> Bool {
        if isEscaped {
            isEscaped = false
            return false
        }
        if byte == Self.backslash {
            isEscaped = true
            return false
        }
        guard byte == Self.quote else { return false }
        string = nil
        return true
    }

    // MARK: - Bytes

    private static let quote = UInt8(ascii: "\"")
    private static let backslash = UInt8(ascii: "\\")
    private static let comma = UInt8(ascii: ",")
    private static let colon = UInt8(ascii: ":")
    private static let openObject = UInt8(ascii: "{")
    private static let closeObject = UInt8(ascii: "}")
    private static let openArray = UInt8(ascii: "[")
    private static let closeArray = UInt8(ascii: "]")
    private static let space = UInt8(ascii: " ")
    private static let tab = UInt8(ascii: "\t")
    private static let newline = UInt8(ascii: "\n")
    private static let carriageReturn = UInt8(ascii: "\r")

    private static func isDelimiter(_ byte: UInt8) -> Bool {
        switch byte {
        case comma, closeArray, closeObject, space, tab, newline, carriageReturn: true
        default: false
        }
    }
}
