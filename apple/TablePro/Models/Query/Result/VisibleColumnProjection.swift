//
//  VisibleColumnProjection.swift
//  TablePro
//

import TableProPluginKit

struct VisibleColumnProjection: Sendable {
    let indices: [Int]?

    static let identity = VisibleColumnProjection(indices: nil)

    func including(_ index: Int?) -> VisibleColumnProjection {
        guard let index, let indices, !indices.contains(index) else { return self }
        return VisibleColumnProjection(indices: indices + [index])
    }

    func columns(_ all: [String]) -> [String] {
        guard let indices else { return all }
        return indices.compactMap { all.indices.contains($0) ? all[$0] : nil }
    }

    func columnTypes(_ all: [ColumnType]) -> [ColumnType] {
        guard let indices else { return all }
        return indices.compactMap { all.indices.contains($0) ? all[$0] : nil }
    }

    func values(_ all: [PluginCellValue]) -> [PluginCellValue] {
        guard let indices else { return all }
        return indices.map { all.indices.contains($0) ? all[$0] : .null }
    }

    func values(byColumn all: [Int: String]) -> [Int: String] {
        guard let indices, !all.isEmpty else { return all }
        var projected: [Int: String] = [:]
        for (position, index) in indices.enumerated() {
            projected[position] = all[index]
        }
        return projected
    }

    func masks(_ all: ColumnMasks) -> ColumnMasks {
        guard let indices else { return all }
        var styles: [Int: MaskingStyle] = [:]
        for (position, index) in indices.enumerated() {
            styles[position] = all.styles[index]
        }
        return ColumnMasks(styles: styles)
    }

    /// The positions, in the projected order, of the columns a row has no field for.
    func absentColumns(_ all: Set<Int>) -> Set<Int> {
        positions(of: all)
    }

    /// Where the given data columns land in the projected order; a column the projection leaves out lands nowhere.
    func positions(of dataIndices: Set<Int>) -> Set<Int> {
        guard let indices else { return dataIndices }
        return Set(indices.indices.filter { dataIndices.contains(indices[$0]) })
    }
}
