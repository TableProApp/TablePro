//
//  QueryClassifier+DynamoDB.swift
//  TablePro
//

import Foundation
import TableProSQLGrammar
import TableProUtilities

// Tiering a DynamoDB request by the action it names and what its body asks for.
//
// A request is one statement of its own, so it is tiered where every split statement is, under each reading. A read is
// safe. A write is a write, and destructive where the request takes data or a safeguard away: deleting a table, an index
// or a replica, turning deletion protection, the stream or point-in-time recovery off, changing the encryption key of a
// table or a replica, shortening the recovery period, enabling a TTL that expires items, or deleting items in a batch or
// a transaction. A table or backup setting this reader does not know is destructive, since a newer API can take
// something away with it. An action it does not know is destructive, because a plugin from the registry can be newer
// than the app and run one this list has never heard of. A body it cannot read is the worst its action can do, because
// the text no longer shows which of those requests will run and the driver may still send it. Text after the body that
// is not a read window is tiered as statements of its own, which is how a gate reads statements joined without a
// semicolon. PartiQL keeps the SQL rules, including the PartiQL a request carries in its body.
extension QueryClassifier {
    static func dynamoDBClassification(_ statement: String, grammar: SQLLexicalGrammar) -> QueryClassification? {
        guard let request = DynamoDBRequestStatement(statement, grammar: grammar) else { return nil }
        return QueryClassification(tier: dynamoDBTier(of: request), reachesFilesystemOrExecutesCode: false)
    }

    /// Nil for PartiQL, which the SQL rule answers. A request deletes everything only through the PartiQL it carries
    /// or the statements after it.
    static func dynamoDBDeletesEveryRow(_ statement: String, grammar: SQLLexicalGrammar) -> Bool? {
        guard let request = DynamoDBRequestStatement(statement, grammar: grammar) else { return nil }
        let carried = request.partiQLStatements ?? []
        let following = request.hasOnlyReadWindowAfterBody ? [] : [request.trailingText]
        return (carried + following).contains { isDangerousQuery($0, databaseType: .dynamodb) }
    }

    // Nil for PartiQL. A request reads or changes items, or defines a table, its TTL, its backups or its tags. The
    // PartiQL it carries and the text after its body are read by the SQL rule.
    static func dynamoDBIsDataStatement(_ statement: String, grammar: SQLLexicalGrammar) -> Bool? {
        guard let request = DynamoDBRequestStatement(statement, grammar: grammar) else { return nil }
        guard let action = request.action else { return false }
        switch action {
        case .createTable, .updateTable, .deleteTable, .updateTimeToLive, .updateContinuousBackups, .tagResource,
             .untagResource:
            return false
        case .executeStatement, .executeTransaction, .batchExecuteStatement:
            guard let carried = request.partiQLStatements, carried.count == request.partiQLEntryCount,
                  carried.allSatisfy({ isSQLDataStatement($0, databaseType: .dynamodb) == true })
            else { return false }
        case .browse, .scan, .query, .getItem, .batchGetItem, .transactGetItems, .describeTable, .listTables,
             .describeTimeToLive, .describeContinuousBackups, .listTagsOfResource, .describeLimits, .putItem,
             .updateItem, .deleteItem, .batchWriteItem, .transactWriteItems:
            break
        }
        return request.hasOnlyReadWindowAfterBody || isSQLDataStatement(request.trailingText, databaseType: .dynamodb) == true
    }

    private static func dynamoDBTier(of request: DynamoDBRequestStatement) -> QueryTier {
        guard let action = request.action else { return .destructive }
        guard let body = request.body, body.isObject else { return worstTier(of: action) }
        let floor: QueryTier = action == .deleteTable ? .destructive : .safe
        let requestTier = QueryClassification.worse(floor, dynamoDBBodyTier(action: action, body: body, request: request))
        guard !request.hasOnlyReadWindowAfterBody else { return requestTier }
        return QueryClassification.worse(requestTier, classifyTier(request.trailingText, databaseType: .dynamodb))
    }

    private static func worstTier(of action: DynamoDBRequestAction) -> QueryTier {
        switch action {
        case .deleteTable, .updateTable, .updateTimeToLive, .updateContinuousBackups, .batchWriteItem,
             .transactWriteItems, .executeStatement, .executeTransaction, .batchExecuteStatement:
            return .destructive
        case .browse, .scan, .query, .getItem, .batchGetItem, .transactGetItems, .describeTable, .listTables,
             .describeTimeToLive, .describeContinuousBackups, .listTagsOfResource, .describeLimits, .putItem,
             .updateItem, .deleteItem, .createTable, .tagResource, .untagResource:
            return .write
        }
    }

    private static func dynamoDBBodyTier(
        action: DynamoDBRequestAction,
        body: DynamoDBRequestJSON,
        request: DynamoDBRequestStatement
    ) -> QueryTier {
        switch action {
        case .browse, .scan, .query, .getItem, .batchGetItem, .transactGetItems, .describeTable, .listTables,
             .describeTimeToLive, .describeContinuousBackups, .listTagsOfResource, .describeLimits:
            return .safe
        case .putItem, .updateItem, .deleteItem, .createTable, .tagResource, .untagResource:
            return .write
        case .deleteTable:
            return .destructive
        case .updateTable:
            return updateTableTakesSomethingAway(body) ? .destructive : .write
        case .updateTimeToLive:
            return timeToLiveStaysOff(body) ? .write : .destructive
        case .updateContinuousBackups:
            return pointInTimeRecoveryStaysOn(body) ? .write : .destructive
        case .batchWriteItem:
            return batchDeletesItems(body) ? .destructive : .write
        case .transactWriteItems:
            return transactionDeletesItems(body) ? .destructive : .write
        case .executeStatement, .executeTransaction, .batchExecuteStatement:
            return carriedPartiQLTier(request, floor: action == .executeStatement ? .write : .safe)
        }
    }

    // The UpdateTable members that change a setting without taking data or a safeguard away. Indexes, replicas and
    // witnesses are read entry by entry, since each entry may delete one. Encryption is not among them: the text does not
    // show the key in force, so any change may drop the owner's own key.
    private static let updateTableSettings: Set<String> = [
        "TableName", "AttributeDefinitions", "BillingMode", "ProvisionedThroughput", "OnDemandThroughput",
        "WarmThroughput", "StreamSpecification", "TableClass", "MultiRegionConsistency",
        "DeletionProtectionEnabled", "GlobalSecondaryIndexUpdates", "ReplicaUpdates", "GlobalTableWitnessUpdates",
    ]

    private static func updateTableTakesSomethingAway(_ body: DynamoDBRequestJSON) -> Bool {
        let deletesEntry = ["GlobalSecondaryIndexUpdates", "ReplicaUpdates", "GlobalTableWitnessUpdates"].contains { key in
            body.values(forKey: key).flatMap(\.elements).contains { $0.hasMember("Delete") }
        }
        let liftsProtection = body.values(forKey: "DeletionProtectionEnabled").contains { $0.boolValue != true }
        let changesReplicaKey = body.values(forKey: "ReplicaUpdates")
            .flatMap(\.elements)
            .flatMap { $0.values(forKey: "Update") }
            .contains { $0.hasMember("KMSMasterKeyId") }
        return deletesEntry || liftsProtection || changesReplicaKey || !streamStaysOn(body)
            || !hasOnlyMembers(updateTableSettings, body)
    }

    // A stream turned off stops recording changes, and one turned back on is a new stream its consumers do not read.
    private static func streamStaysOn(_ body: DynamoDBRequestJSON) -> Bool {
        body.values(forKey: "StreamSpecification").allSatisfy { specification in
            let settings = specification.values(forKey: "StreamEnabled")
            return !settings.isEmpty && settings.allSatisfy { $0.boolValue == true }
        }
    }

    private static func hasOnlyMembers(_ known: Set<String>, _ object: DynamoDBRequestJSON) -> Bool {
        guard case .object(let members) = object else { return false }
        return members.allSatisfy { member in known.contains { $0.caseInsensitiveCompare(member.key) == .orderedSame } }
    }

    /// Enabling a TTL starts DynamoDB deleting every item whose attribute has passed, so only a request that visibly
    /// keeps TTL off is an ordinary write.
    private static func timeToLiveStaysOff(_ body: DynamoDBRequestJSON) -> Bool {
        let settings = body.values(forKey: "TimeToLiveSpecification").flatMap { $0.values(forKey: "Enabled") }
        return !settings.isEmpty && settings.allSatisfy { $0.boolValue == false }
    }

    /// DynamoDB keeps restore points only for the recovery period, and the text does not show the period in force, so
    /// only the longest one, which a request that names none also gets, visibly takes none away.
    private static func pointInTimeRecoveryStaysOn(_ body: DynamoDBRequestJSON) -> Bool {
        let specifications = body.values(forKey: "PointInTimeRecoverySpecification")
        let settings = specifications.flatMap { $0.values(forKey: "PointInTimeRecoveryEnabled") }
        let periods = specifications.flatMap { $0.values(forKey: "RecoveryPeriodInDays") }
        return hasOnlyMembers(["TableName", "PointInTimeRecoverySpecification"], body)
            && specifications.allSatisfy { hasOnlyMembers(["PointInTimeRecoveryEnabled", "RecoveryPeriodInDays"], $0) }
            && !settings.isEmpty
            && settings.allSatisfy { $0.boolValue == true }
            && periods.allSatisfy { $0 == .number(longestRecoveryPeriodInDays) }
    }

    private static let longestRecoveryPeriodInDays = "35"

    private static func batchDeletesItems(_ body: DynamoDBRequestJSON) -> Bool {
        body.values(forKey: "RequestItems")
            .flatMap(\.memberValues)
            .flatMap(\.elements)
            .contains { $0.hasMember("DeleteRequest") }
    }

    private static func transactionDeletesItems(_ body: DynamoDBRequestJSON) -> Bool {
        body.values(forKey: "TransactItems")
            .flatMap(\.elements)
            .contains { $0.hasMember("Delete") }
    }

    /// The worst tier of the PartiQL a request carries, and a write when any entry hides its statement.
    private static func carriedPartiQLTier(_ request: DynamoDBRequestStatement, floor: QueryTier) -> QueryTier {
        guard let statements = request.partiQLStatements,
              !statements.isEmpty,
              statements.count == request.partiQLEntryCount
        else { return .write }
        return statements.reduce(floor) { worst, statement in
            QueryClassification.worse(worst, classifyTier(statement, databaseType: .dynamodb))
        }
    }
}
