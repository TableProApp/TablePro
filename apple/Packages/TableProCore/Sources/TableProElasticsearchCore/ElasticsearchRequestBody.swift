import Foundation

public enum ElasticsearchRequestBody {
    // `_bulk`, `_msearch` and the other endpoints that read one document per line refuse a body whose last line has no
    // line break. After a single JSON document it is only whitespace, so every body gets one and no endpoint is listed.
    public static func data(for text: String) -> Data {
        let body = Data(text.utf8)
        return body.last == UInt8(ascii: "\n") ? body : body + [UInt8(ascii: "\n")]
    }
}
