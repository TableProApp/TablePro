//
//  PostgreSQLRoutineCallFormTests.swift
//  PostgreSQLDriverTests
//

import Foundation
import TableProPluginKit
import Testing

struct PostgreSQLRoutineCallFormTests {
    // The columns of `PostgreSQLRoutineDebugProtocol.routineQuery`, in order.
    private static func routine(
        kind: String = "f",
        volatility: String = "v",
        schema: String = "public",
        name: String = "place_order",
        returnsRecord: Bool = false,
        returnsTrigger: Bool = false,
        types: String = "{}",
        names: String? = nil,
        modes: String? = nil,
        defaultCount: Int = 0,
        takesPseudoType: Bool = false,
        castTypes: String = "{}",
        defaults: String? = "{}"
    ) -> PostgreSQLDebugRoutine {
        PostgreSQLDebugRoutine(
            row: [
                "postgres", nil, "f", "t", "t", kind, volatility, "sql", schema, name, "",
                returnsRecord ? "t" : "f", returnsTrigger ? "t" : "f", types, names, modes, String(defaultCount),
                takesPseudoType ? "t" : "f", nil, castTypes, defaults
            ],
            identity: "16500"
        )
    }

    private static func listed(
        returnType: String? = "integer",
        signature: String? = "(a integer)",
        identity: String? = "16500",
        language: String = "sql"
    ) -> PluginRoutineInfo {
        PluginRoutineInfo(
            name: "f", kind: .function, schema: "public", returnType: returnType, language: language,
            argumentSignature: signature, identity: identity
        )
    }

    private static let procedure = routine(
        kind: "p",
        types: "{integer,integer,text}",
        names: "{b,a,c}",
        modes: "{o,i,b}",
        defaultCount: 2,
        castTypes: #"{"\"pg_catalog\".\"int4\"","\"pg_catalog\".\"int4\"","\"pg_catalog\".\"text\""}"#,
        defaults: #"{NULL,5,"'cc'::text"}"#
    )

    @Test("Each value is a cast marker, and an output of a procedure a typed NULL")
    func markersAreCast() throws {
        let form = try PostgreSQLRoutineCallForm.form(for: Self.procedure)
        #expect(form.parameters.map(\.takesValue) == [false, true, true])
        #expect(form.parameters.map(\.defaultValue) == [.none, .declared, .declared])
        #expect(!form.isRepeatable)
        #expect(try form.statement([nil, "a", "c"])
            == #"CALL "public"."place_order"(NULL::"pg_catalog"."int4", :a::pg_catalog.int4, :c::pg_catalog.text)"#)
    }

    @Test("A parameter left out takes the default it declares, whatever comes after it")
    func omittedParametersKeepTheirDefault() throws {
        let form = try PostgreSQLRoutineCallForm.form(for: Self.procedure)
        #expect(try form.statement([nil, nil, "c"])
            == #"CALL "public"."place_order"(NULL::"pg_catalog"."int4", (5)::pg_catalog.int4, :c::pg_catalog.text)"#)
    }

    @Test("A default the server can't show is not offered")
    func unreadableDefault() throws {
        let routine = Self.routine(
            types: "{integer}", names: "{a}", defaultCount: 1, castTypes: #"{"\"pg_catalog\".\"int4\""}"#, defaults: nil
        )
        #expect(try PostgreSQLRoutineCallForm.form(for: routine).parameters.map(\.defaultValue) == [.none])
    }

    @Test("A function is read as a table, and one returning a bare record as a value")
    func functions() throws {
        let rows = Self.routine(volatility: "s", name: "Odd\"; f")
        let form = try PostgreSQLRoutineCallForm.form(for: rows)
        #expect(form.isRepeatable)
        #expect(try form.statement([]) == #"SELECT * FROM "public"."Odd""; f"()"#)
        let record = Self.routine(returnsRecord: true)
        #expect(try PostgreSQLRoutineCallForm.form(for: record).statement([]) == #"SELECT "public"."place_order"()"#)
    }

    @Test("A variadic parameter takes one array")
    func variadic() throws {
        let routine = Self.routine(
            types: "{text,text[]}", names: "{sep,parts}", modes: "{i,v}",
            castTypes: #"{"\"pg_catalog\".\"text\"","\"pg_catalog\".\"_text\""}"#
        )
        let sql = try PostgreSQLRoutineCallForm.form(for: routine).statement(["sep", "parts"])
        #expect(sql.hasSuffix("(:sep::pg_catalog.text, VARIADIC :parts::pg_catalog._text)"))
    }

    @Test("Only a plain pg_catalog name loses its quotes", arguments: [
        (#""pg_catalog"."int4""#, "pg_catalog.int4"),
        (#""pg_catalog"."_text""#, "pg_catalog._text"),
        (#""public"."mood""#, #""public"."mood""#),
        (#""pg_catalog"."Odd""#, #""pg_catalog"."Odd""#),
        (#""pg_catalog"."a"".""b""#, #""pg_catalog"."a"".""b""#)
    ])
    func readableTypeNames(quoted: String, expected: String) {
        #expect(PostgreSQLRoutineCallForm.readableTypeName(quoted) == expected)
    }

    @Test("A trigger function and a polymorphic one are refused after the read too")
    func refusals() {
        #expect(throws: PluginRoutineRunError.self) {
            try PostgreSQLRoutineCallForm.form(for: Self.routine(returnsTrigger: true))
        }
        #expect(throws: PluginRoutineRunError.unsupportedParameter(name: "a", typeName: "anyelement")) {
            try PostgreSQLRoutineCallForm.form(
                for: Self.routine(types: "{anyelement}", names: "{a}", takesPseudoType: true)
            )
        }
    }

    @Test("The command shows for any language a statement can call")
    func callableRoutines() {
        #expect(PostgreSQLRoutineDebugProtocol.isCallable(Self.listed()))
        #expect(PostgreSQLRoutineDebugProtocol.isCallable(Self.listed(language: "c")))
        #expect(!PostgreSQLRoutineDebugProtocol.isCallable(Self.listed(returnType: "trigger")))
        #expect(!PostgreSQLRoutineDebugProtocol.isCallable(Self.listed(signature: "(a anyelement)")))
        #expect(!PostgreSQLRoutineDebugProtocol.isCallable(Self.listed(identity: nil)))
    }
}
