import Foundation
@testable import TableProR2SQLCore
import Testing

struct R2SQLAddressTests {
    private static func url(account: String, bucket: String) -> URL? {
        R2SQLConnectionConfig(accountId: account, bucket: bucket, token: "t").queryURL
    }

    @Test("An account or a bucket stays one part of the path")
    func namesStaySegments() {
        #expect(
            Self.url(account: "Bearer abc", bucket: "logs/../x")?.absoluteString
                == "https://api.sql.cloudflarestorage.com/api/v1/accounts/Bearer%20abc/r2-sql/query/logs%2F..%2Fx"
        )
        #expect(Self.url(account: "..", bucket: "logs") == nil)
        #expect(Self.url(account: "1a2b", bucket: ".") == nil)
    }

    @Test("An answer that repeats the address is not shown", arguments: [
        #"{"success":false,"errors":[{"code":7003,"message":"Could not route to /api/v1/accounts/Bearer%20abc/r2-sql"}]}"#,
        "Not found: /api/v1/accounts/Bearer%20abc/r2-sql",
        #"{"path":"\/api\/v1\/accounts\/Bearer%20abc"}"#,
        #"{"path":"\u002fapi\u002fv1\u002faccounts\u002fBearer%20abc"}"#,
        "%2Fapi%2Fv1%2Faccounts%2FBearer%20abc",
        String(repeating: "x", count: 280) + "/api/v1/accounts/Bearer%20abc"
    ])
    func addressIsNotRepeated(body: String) throws {
        let error = try #require(throws: R2SQLError.self) {
            try R2SQLResponseDecoder.decode(R2SQLHTTPResponse(statusCode: 404, body: Data(body.utf8)))
        }
        for text in [try #require(error.errorDescription), String(describing: error)] {
            #expect(!text.contains("Bearer") && !text.contains("accounts"))
        }
    }

    @Test("A refused token is not blamed on the account")
    func refusedTokenIsNamed() throws {
        let body = #"{"success":false,"errors":[{"code":10000,"message":"No access to /api/v1/accounts/abc/r2-sql"}]}"#
        let error = try #require(throws: R2SQLError.self) {
            try R2SQLResponseDecoder.decode(R2SQLHTTPResponse(statusCode: 403, body: Data(body.utf8)))
        }
        #expect(error.errorDescription?.hasPrefix("HTTP 403. The API token needs") == true)
    }

    @Test("Any other text of the server is kept")
    func otherTextIsKept() throws {
        let body = #"{"success":false,"errors":[{"code":0,"message":"no table /accounts/x"}]}"#
        let error = try #require(throws: R2SQLError.self) {
            try R2SQLResponseDecoder.decode(R2SQLHTTPResponse(statusCode: 400, body: Data(body.utf8)))
        }
        #expect(error.errorDescription == "no table /accounts/x")
    }
}
