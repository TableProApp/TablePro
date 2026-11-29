import Foundation
import TableProPluginKit
import Testing

struct KeyspacesSigV4Tests {
    private let credentials = AWSCredentials(
        accessKeyId: "AKIDEXAMPLE",
        secretAccessKey: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        sessionToken: nil
    )
    private let fixedDate = Date(timeIntervalSince1970: 1_440_938_160)
    private let awsNonce = Data("91703fdc2ef562e19fbdab0f58e42fe5".utf8)
    private let awsInstant = Date(timeIntervalSince1970: 1_591_742_511)

    @Test("The initial SASL response is SigV4 followed by two null bytes")
    func initialResponse() {
        #expect(Array(KeyspacesSigV4.initialResponse.utf8) == [0x53, 0x69, 0x67, 0x56, 0x34, 0x00, 0x00])
    }

    @Test("Extracts the 32-byte nonce that follows the nonce= marker")
    func nonceExtraction() {
        let nonceBytes = Data((0..<32).map { UInt8($0) })
        var challenge = Data("nonce=".utf8)
        challenge.append(nonceBytes)
        challenge.append(Data(",foo=bar".utf8))
        #expect(KeyspacesSigV4.nonce(fromChallenge: challenge) == nonceBytes)
    }

    @Test("Returns nil when the challenge has no nonce")
    func nonceMissing() {
        #expect(KeyspacesSigV4.nonce(fromChallenge: Data("hello".utf8)) == nil)
    }

    @Test("Returns nil when the nonce is shorter than 32 bytes")
    func nonceTruncated() {
        let challenge = Data("nonce=".utf8) + Data((0..<10).map { UInt8($0) })
        #expect(KeyspacesSigV4.nonce(fromChallenge: challenge) == nil)
    }

    @Test("The auth response carries signature, access key, and amzdate")
    func authResponseShape() {
        let nonce = Data((0..<32).map { UInt8($0) })
        let response = KeyspacesSigV4.authResponse(
            nonce: nonce, credentials: credentials, region: "us-east-1", now: fixedDate
        )
        let fields = responseFields(response)
        #expect(fields["access_key"] == "AKIDEXAMPLE")
        #expect(fields["amzdate"] == "2015-08-30T12:36:00.000Z")
        #expect(fields["signature"]?.count == 64)
        #expect(fields["session_token"] == nil)
    }

    @Test("A session token is included for temporary credentials")
    func includesSessionToken() {
        let temporary = AWSCredentials(
            accessKeyId: "ASIA", secretAccessKey: "secret", sessionToken: "TEMP_TOKEN"
        )
        let response = KeyspacesSigV4.authResponse(
            nonce: Data(repeating: 7, count: 32), credentials: temporary, region: "eu-west-1", now: fixedDate
        )
        #expect(response.contains("session_token=TEMP_TOKEN"))
    }

    @Test("Same inputs produce the same signature")
    func deterministic() {
        let nonce = Data(repeating: 9, count: 32)
        let first = KeyspacesSigV4.authResponse(nonce: nonce, credentials: credentials, region: "us-east-1", now: fixedDate)
        let second = KeyspacesSigV4.authResponse(nonce: nonce, credentials: credentials, region: "us-east-1", now: fixedDate)
        #expect(first == second)
    }

    @Test("Matches the response AWS's Keyspaces SigV4 plugins produce for their shared test vector")
    func awsReferenceVector() {
        let response = KeyspacesSigV4.authResponse(
            nonce: awsNonce, credentials: awsCredentials(sessionToken: nil), region: "us-west-2", now: awsInstant
        )
        #expect(response == "signature=7f3691c18a81b8ce7457699effbfae5b09b4e0714ab38c1292dbdf082c9ddd87"
            + ",access_key=UserID-1,amzdate=2020-06-09T22:41:51.000Z")
    }

    @Test("Appends the session token after the AWS reference signature")
    func awsReferenceVectorWithSessionToken() {
        let response = KeyspacesSigV4.authResponse(
            nonce: awsNonce, credentials: awsCredentials(sessionToken: "sess-token-1"), region: "us-west-2", now: awsInstant
        )
        #expect(response == "signature=7f3691c18a81b8ce7457699effbfae5b09b4e0714ab38c1292dbdf082c9ddd87"
            + ",access_key=UserID-1,amzdate=2020-06-09T22:41:51.000Z,session_token=sess-token-1")
    }

    @Test("amzdate carries milliseconds, truncated, and never rolls into the next second", arguments: zip(
        [1_735_689_600.0, 1_735_689_600.0005, 1_735_689_600.001, 1_735_689_600.25, 1_735_689_600.9995, 1_767_225_599.9999],
        [
            "2025-01-01T00:00:00.000Z", "2025-01-01T00:00:00.000Z", "2025-01-01T00:00:00.001Z",
            "2025-01-01T00:00:00.250Z", "2025-01-01T00:00:00.999Z", "2025-12-31T23:59:59.999Z"
        ]
    ))
    func amzDateMilliseconds(secondsSince1970: TimeInterval, expected: String) {
        let response = KeyspacesSigV4.authResponse(
            nonce: awsNonce,
            credentials: awsCredentials(sessionToken: nil),
            region: "us-west-2",
            now: Date(timeIntervalSince1970: secondsSince1970)
        )
        #expect(responseFields(response)["amzdate"] == expected)
    }

    private func awsCredentials(sessionToken: String?) -> AWSCredentials {
        AWSCredentials(accessKeyId: "UserID-1", secretAccessKey: "UserSecretKey-1", sessionToken: sessionToken)
    }

    private func responseFields(_ response: String) -> [String: String] {
        Dictionary(uniqueKeysWithValues: response.split(separator: ",").compactMap { pair -> (String, String)? in
            let parts = pair.split(separator: "=", maxSplits: 1)
            guard parts.count == 2 else { return nil }
            return (String(parts[0]), String(parts[1]))
        })
    }
}
