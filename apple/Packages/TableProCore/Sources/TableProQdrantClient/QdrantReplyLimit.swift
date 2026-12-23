import Foundation
import TableProQdrantCore
import TableProWireIO

public enum QdrantReplyLimit {
    // `columns` are the grid's own when it knows them, so a payload key it does not show is not counted.
    public static func points(rowCap: Int?, byteLimit: Int, columns: [String]? = nil) -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: [[.member("result"), .member("points")], [.member("result")]],
            rowCap: rowCap,
            byteLimit: byteLimit
        ) { item in
            guard let json = try? JSONSerialization.jsonObject(with: item), let point = QdrantPoint.parse(json) else {
                return 0
            }
            return point.cellBytes(columns: columns ?? QdrantPoint.columns(of: [point], collection: nil))
        }
    }

    private static let pointLists: Set<String> = ["query", "search", "recommend", "discover", "scroll"]

    // Whether every row of the reply is a point: a batch, a grouping or a facet answers another shape, which the
    // console shows as JSON and a cut would misstate.
    public static func answersPoints(_ request: QdrantConsoleRequest) -> Bool {
        guard request.kind.tier == .read, request.method.uppercased() == "POST",
              let route = QdrantPathEncoding.segments(of: request.path),
              route.count >= 3, route[0] == "collections", route[2] == "points"
        else { return false }
        return route.count == 3 || (route.count == 4 && pointLists.contains(route[3]))
    }
}
