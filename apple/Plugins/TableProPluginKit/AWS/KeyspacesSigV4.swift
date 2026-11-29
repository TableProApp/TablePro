import Foundation

public enum KeyspacesSigV4 {
    public static let initialResponse = "SigV4\u{0}\u{0}"
    public static let nonceKey = "nonce="
    public static let nonceLength = 32
    private static let service = "cassandra"
    private static let expirySeconds = 900

    public static func nonce(fromChallenge challenge: Data) -> Data? {
        let key = Data(nonceKey.utf8)
        guard let range = challenge.range(of: key) else { return nil }
        let start = range.upperBound
        let end = start + nonceLength
        guard end <= challenge.endIndex else { return nil }
        return challenge.subdata(in: start..<end)
    }

    public static func authResponse(
        nonce: Data,
        credentials: AWSCredentials,
        region: String,
        now: Date = Date()
    ) -> String {
        let (amzDate, dateStamp) = requestTimestamps(at: now)

        let scope = "\(dateStamp)/\(region)/\(service)/aws4_request"
        let credential = "\(credentials.accessKeyId)/\(scope)"

        let params: [(String, String)] = [
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256"),
            ("X-Amz-Credential", credential),
            ("X-Amz-Date", amzDate),
            ("X-Amz-Expires", String(expirySeconds))
        ]
        let query = params
            .map { (AWSSigV4.uriEncode($0.0), AWSSigV4.uriEncode($0.1)) }
            .sorted { $0.0 < $1.0 }
            .map { "\($0.0)=\($0.1)" }
            .joined(separator: "&")

        let payloadHash = AWSSigV4.sha256Hex(nonce)
        let canonicalRequest = "PUT\n/authenticate\n\(query)\nhost:\(service)\n\nhost\n\(payloadHash)"

        let stringToSign = [
            "AWS4-HMAC-SHA256",
            amzDate,
            scope,
            AWSSigV4.sha256Hex(Data(canonicalRequest.utf8))
        ].joined(separator: "\n")

        let signingKey = AWSSigV4.deriveSigningKey(
            secretKey: credentials.secretAccessKey,
            dateStamp: dateStamp,
            region: region,
            service: service
        )
        let signature = AWSSigV4.hmacHex(key: signingKey, data: Data(stringToSign.utf8))

        var response = "signature=\(signature),access_key=\(credentials.accessKeyId),amzdate=\(amzDate)"
        if let sessionToken = credentials.sessionToken, !sessionToken.isEmpty {
            response += ",session_token=\(sessionToken)"
        }
        return response
    }

    // Keyspaces reads amzdate as an ISO 8601 instant with milliseconds, as AWS's own plugins send it,
    // and answers the compact SigV4 form with a server error.
    private static func requestTimestamps(at date: Date) -> (amzDate: String, dateStamp: String) {
        // Rounding to microseconds first keeps a Double just under a millisecond from losing it.
        let microseconds = Int64((date.timeIntervalSince1970 * 1_000_000).rounded())
        let milliseconds = microseconds / 1_000
        let wholeSecond = Date(timeIntervalSince1970: TimeInterval(milliseconds / 1_000))
        let fraction = String(milliseconds % 1_000)

        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
        let amzDate = formatter.string(from: wholeSecond)
            + "." + String(repeating: "0", count: 3 - fraction.count) + fraction + "Z"
        formatter.dateFormat = "yyyyMMdd"
        return (amzDate, formatter.string(from: wholeSecond))
    }
}
