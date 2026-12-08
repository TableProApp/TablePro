//
//  PostgreSQLPlanParserTests.swift
//  TableProTests
//
//  Tests for parsing PostgreSQL EXPLAIN (FORMAT JSON) output into a QueryPlan tree.
//

import Foundation
@testable import TablePro
import Testing

struct PostgreSQLPlanParserTests {
    private let parser = PostgreSQLPlanParser()

    private let estimatedPlan = """
    [
      {
        "Plan": {
          "Node Type": "Hash Join",
          "Join Type": "Inner",
          "Startup Cost": 1.09,
          "Total Cost": 40.35,
          "Plan Rows": 220,
          "Plan Width": 68,
          "Plans": [
            {
              "Node Type": "Seq Scan",
              "Relation Name": "orders",
              "Schema": "public",
              "Alias": "o",
              "Startup Cost": 0.00,
              "Total Cost": 30.20,
              "Plan Rows": 200,
              "Plan Width": 36,
              "Filter": "(status = 'paid'::text)"
            },
            {
              "Node Type": "Hash",
              "Startup Cost": 1.04,
              "Total Cost": 1.04,
              "Plan Rows": 4,
              "Plan Width": 32
            }
          ]
        }
      }
    ]
    """

    @Test("Parses the node tree, costs and relations")
    func parsesEstimatedPlan() throws {
        let plan = try #require(parser.parse(rawText: estimatedPlan))

        #expect(plan.rootNode.operation == "Hash Join")
        #expect(plan.rootNode.estimatedStartupCost == 1.09)
        #expect(plan.rootNode.estimatedTotalCost == 40.35)
        #expect(plan.rootNode.estimatedRows == 220)
        #expect(plan.rootNode.estimatedWidth == 68)
        #expect(plan.rootNode.children.count == 2)

        let seqScan = plan.rootNode.children[0]
        #expect(seqScan.operation == "Seq Scan")
        #expect(seqScan.relation == "orders")
        #expect(seqScan.schema == "public")
        #expect(seqScan.alias == "o")
        #expect(seqScan.costRangeText(fractionDigits: 2) == "0.00..30.20")
    }

    @Test("Keeps unrecognised keys as node properties")
    func keepsExtraKeysAsProperties() throws {
        let plan = try #require(parser.parse(rawText: estimatedPlan))

        #expect(plan.rootNode.properties["Join Type"] == "Inner")
        #expect(plan.rootNode.children[0].properties["Filter"] == "(status = 'paid'::text)")
        #expect(plan.rootNode.properties["Node Type"] == nil)
        #expect(plan.rootNode.properties["Total Cost"] == nil)
    }

    @Test("Cost fractions are a node's share of the plan's total work")
    func computesCostFractions() throws {
        let plan = try #require(parser.parse(rawText: estimatedPlan))

        let root = try #require(plan.rootNode.costFraction)
        #expect(root > 0)
        #expect(plan.rootNode.children.allSatisfy { ($0.costFraction ?? -1) >= 0 })
        #expect((plan.rootNode.children[0].costFraction ?? 0) > (plan.rootNode.children[1].costFraction ?? 0))

        let total = ([plan.rootNode] + plan.rootNode.children).compactMap(\.costFraction).reduce(0, +)
        #expect(abs(total - 1) < 0.0001)
    }

    @Test("Reads planning and execution time from an ANALYZE plan")
    func parsesAnalyzeTimings() throws {
        let analyzePlan = """
        [
          {
            "Plan": {
              "Node Type": "Seq Scan",
              "Relation Name": "users",
              "Startup Cost": 0.00,
              "Total Cost": 12.50,
              "Plan Rows": 250,
              "Plan Width": 40,
              "Actual Startup Time": 0.015,
              "Actual Total Time": 0.132,
              "Actual Rows": 250,
              "Actual Loops": 1
            },
            "Planning Time": 0.183,
            "Execution Time": 0.201
          }
        ]
        """

        let plan = try #require(parser.parse(rawText: analyzePlan))

        #expect(plan.planningTime == 0.183)
        #expect(plan.executionTime == 0.201)
        #expect(plan.rootNode.actualStartupTime == 0.015)
        #expect(plan.rootNode.actualTotalTime == 0.132)
        #expect(plan.rootNode.actualRows == 250)
        #expect(plan.rootNode.actualLoops == 1)
    }

    @Test("PostgreSQL 9.3 and earlier report the run time as Total Runtime")
    func readsTotalRuntimeFromOlderServers() throws {
        let legacyPlan = """
        [
          {
            "Plan": {
              "Node Type": "Result",
              "Startup Cost": 0.00,
              "Total Cost": 0.01,
              "Plan Rows": 1,
              "Plan Width": 0,
              "Actual Startup Time": 0.191,
              "Actual Total Time": 0.193,
              "Actual Rows": 1,
              "Actual Loops": 1
            },
            "Triggers": [],
            "Total Runtime": 1.464
          }
        ]
        """

        let plan = try #require(parser.parse(rawText: legacyPlan))

        #expect(plan.executionTime == 1.464)
        #expect(plan.planningTime == nil)
    }

    @Test("Rejects malformed and non-plan input")
    func rejectsMalformedInput() {
        #expect(parser.parse(rawText: "") == nil)
        #expect(parser.parse(rawText: "not json") == nil)
        #expect(parser.parse(rawText: "{}") == nil)
        #expect(parser.parse(rawText: "[]") == nil)
        #expect(parser.parse(rawText: "[{\"NotAPlan\": {}}]") == nil)
    }

    @Test("A whole row count written as a decimal still counts, and a fraction reads as none")
    func readsWholeDecimalRowCounts() throws {
        let raw = """
        [{"Plan": {"Node Type": "Seq Scan", "Plan Rows": 10, "Actual Rows": 3.00, "Actual Loops": 1,
          "Plans": [{"Node Type": "Index Scan", "Actual Rows": 0.33, "Actual Loops": 3}]}}]
        """
        let plan = try #require(parser.parse(rawText: raw))
        #expect(plan.rootNode.estimatedRows == 10)
        #expect(plan.rootNode.actualRows == 3)
        #expect(plan.rootNode.children.first?.actualRows == nil)
        #expect(plan.rootNode.children.first?.actualLoops == 3)
    }

    // Changed on purpose with the core's parser (core ADR 0122): the app printed Foundation's descriptions.
    @Test("A list or a flag among a node's properties reads as JSON")
    func readsPropertiesAsJSON() throws {
        let raw = #"[{"Plan": {"Node Type": "Sort", "Sort Key": ["id", "name"], "Parallel Aware": false}}]"#
        let plan = try #require(parser.parse(rawText: raw))
        #expect(plan.rootNode.properties["Sort Key"] == #"["id","name"]"#)
        #expect(plan.rootNode.properties["Parallel Aware"] == "false")
    }

    @Test("A plan 255 nodes deep reads whole, as Foundation read it")
    func readsDeepPlans() throws {
        var node = #"{"Node Type": "Result"}"#
        for _ in 1..<255 {
            node = #"{"Node Type": "Nested Loop", "Plans": [\#(node)]}"#
        }
        let plan = try #require(parser.parse(rawText: #"[{"Plan": \#(node)}]"#))
        var levels = 1
        var current = plan.rootNode
        while let child = current.children.first {
            current = child
            levels += 1
        }
        #expect(levels == 255)
    }

    @Test("A node with no type is labelled rather than dropped")
    func labelsUnknownNodeType() throws {
        let plan = try #require(parser.parse(rawText: "[{\"Plan\": {\"Total Cost\": 1.0}}]"))
        #expect(plan.rootNode.operation == "Unknown")
    }
}
