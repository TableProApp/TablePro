//
//  QueryPlanAnalyzeOptionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct QueryPlanAnalyzeOptionTests {
    private let explain = ExplainVariant(id: "explain", label: "EXPLAIN", sqlPrefix: "EXPLAIN (FORMAT JSON)", format: .postgresJson)
    private let analyze = ExplainVariant(
        id: "analyze", label: "EXPLAIN ANALYZE", sqlPrefix: "EXPLAIN (ANALYZE, FORMAT JSON)", format: .postgresJson
    )
    private let textAnalyze = ExplainVariant(id: "analyze-text", label: "ANALYZE", sqlPrefix: "EXPLAIN ANALYZE")

    @Test("An estimated plan offers the measured one as its counterpart")
    func estimatedPlanOffersAnalyze() throws {
        let option = try #require(QueryPlanAnalyzeOption.resolve(
            variants: [explain, analyze], planVariant: .declared("explain")
        ))

        #expect(!option.isAnalyzed)
        #expect(option.counterpart.id == "analyze")
    }

    @Test("A measured plan switches back to the estimate")
    func measuredPlanOffersTheEstimate() throws {
        let option = try #require(QueryPlanAnalyzeOption.resolve(
            variants: [explain, analyze], planVariant: .declared("analyze")
        ))

        #expect(option.isAnalyzed)
        #expect(option.counterpart.id == "explain")
    }

    @Test("The counterpart keeps the plan's format when the engine declares several")
    func counterpartKeepsTheFormat() throws {
        let option = try #require(QueryPlanAnalyzeOption.resolve(
            variants: [explain, textAnalyze, analyze], planVariant: .declared("explain")
        ))

        #expect(option.counterpart.id == "analyze")
    }

    @Test("No switch when the engine declares one kind, or the plan came from no declared variant")
    func noSwitchWithoutACounterpart() {
        #expect(QueryPlanAnalyzeOption.resolve(variants: [explain], planVariant: .declared("explain")) == nil)
        #expect(QueryPlanAnalyzeOption.resolve(variants: [explain, analyze], planVariant: nil) == nil)
        #expect(QueryPlanAnalyzeOption.resolve(variants: [explain, analyze], planVariant: .declared("gone")) == nil)
    }

    private func context(
        variant: String,
        database: String = "shop",
        parameterized: Bool = false
    ) -> QueryPlanContext {
        QueryPlanContext(
            id: UUID(),
            identity: QueryPlanIdentity(
                fingerprintHash: 1,
                scope: QueryPlanScope(
                    connectionId: Self.connectionId, databaseType: .postgresql, databaseName: database, schemaName: "public"
                ),
                variantKey: .declared(variant),
                format: .postgresJson
            ),
            subjectSQL: "DELETE FROM orders",
            capturedAt: Date(),
            executionTime: 0,
            storedSnapshotId: nil,
            skipReason: parameterized ? .parameterized : nil
        )
    }

    private static let connectionId = UUID()
    private let here = QueryPlanScope(
        connectionId: connectionId, databaseType: .postgresql, databaseName: "shop", schemaName: "public"
    )

    @Test("A plan is analyzed again only where it ran")
    func analyzeStaysInThePlansScope() {
        #expect(QueryPlanAnalyzeOption.resolve(
            variants: [explain, analyze], context: context(variant: "explain"), currentScope: here
        ) != nil)
        #expect(QueryPlanAnalyzeOption.resolve(
            variants: [explain, analyze], context: context(variant: "explain", database: "archive"), currentScope: here
        ) == nil)
        #expect(QueryPlanAnalyzeOption.resolve(variants: [explain, analyze], context: nil, currentScope: here) == nil)
    }

    @Test("A plan run with bind values offers no Analyze, since the rerun would lose them")
    func parameterizedPlanOffersNoAnalyze() {
        #expect(QueryPlanAnalyzeOption.resolve(
            variants: [explain, analyze], context: context(variant: "explain", parameterized: true), currentScope: here
        ) == nil)
    }

    @Test("A driver plan runs the statement only when it says so")
    func driverPlansDeclareWhetherTheyRun() {
        let measured = ExplainVariant.driverPlan(id: "a", label: "A", format: .plainText, runsStatement: true)
        let estimated = ExplainVariant.driverPlan(id: "e", label: "E", format: .plainText, runsStatement: false)

        #expect(measured.runsStatement)
        #expect(!estimated.runsStatement)
        #expect(analyze.runsStatement)
        #expect(!explain.runsStatement)
    }
}
