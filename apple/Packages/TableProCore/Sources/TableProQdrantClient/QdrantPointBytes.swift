import Foundation

public extension QdrantPoint {
    // The UTF-8 length of the cells the point shows under `columns`, as a read budget counts them.
    func cellBytes(columns: [String]) -> Int {
        row(columns: columns).reduce(0) { total, cell in total + (cell?.utf8.count ?? 0) }
    }
}
