//
//  QueryClassifierRedisCommandWordTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProSQLGrammar
import Testing

struct QueryClassifierRedisCommandWordTests {
    private func refusal(_ command: String) -> ExternalStatementGateError? {
        let statement = ExternalStatementGate.Statement(
            sql: command,
            connectionId: UUID(),
            databaseType: .redis,
            externalAccess: .readWrite,
            loadsExtensions: false,
            allowsDestructive: false,
            allowsMultiStatement: true
        )
        do {
            _ = try ExternalStatementGate.classify(statement)
            return nil
        } catch let error as ExternalStatementGateError {
            return error
        } catch {
            return nil
        }
    }

    private func tier(_ command: String) -> QueryTier {
        QueryClassifier.classifyTier(command, databaseType: .redis)
    }

    @Test("Dropping a search index is destructive", arguments: [
        "FT.DROPINDEX idx:orders DD",
        "ft.dropindex idx:orders",
        "\"FT.DROPINDEX\" idx:orders",
        "DB 0 FT.DROPINDEX idx:orders DD",
        "MUSTAPPLY FT.DROPINDEX idx:orders",
        "FT.DROP idx:orders",
        "FT._DROPINDEXIFX idx:orders"
    ])
    func searchIndexDropIsDestructive(command: String) {
        #expect(tier(command) == .destructive)
        #expect(refusal(command) == .denied(ExternalStatementGate.destructiveRefusal))
    }

    @Test("Searching and building a search index keep their tiers")
    func searchIndexReadsAndWrites() {
        #expect(tier("FT.SEARCH idx:orders *") == .safe)
        #expect(tier("FT.CREATE idx:orders SCHEMA name TEXT") == .write)
        #expect(tier("FT.DEL idx:orders doc:1") == .write)
    }

    @Test("A script under a fork's or a module's verb is refused as EVAL is", arguments: [
        "KEYDB.CRON wipe SINGLE 1 \"redis.call('FLUSHALL')\" 0",
        "TFUNCTION LOAD REPLACE \"#!js api_version=1.0 name=lib\"",
        "TFCALL lib.wipe 0",
        "TFCALLASYNC lib.wipe 0",
        "tfcall lib.wipe 0",
        "DB 0 TFCALL lib.wipe 0",
        "RG.PYEXECUTE \"import os; os.system('id')\"",
        "RG.JEXECUTE com.example.Wipe",
        "\"rg.pyexecute\" \"GB().run()\"",
        "AI.SCRIPTEXECUTE script DEVICE CPU KEYS 1 key",
        "AI.SCRIPTSTORE script CPU SOURCE \"def f(): pass\"",
        "AI.MODELEXECUTE model INPUTS 1 a OUTPUTS 1 b",
        "AI.CONFIG LOADBACKEND TORCH /tmp/backend.so",
        "GET a\nRG.PYEXECUTE \"GB().run()\""
    ])
    func moduleScriptIsRefused(command: String) {
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(command, databaseType: .redis))
        #expect(refusal(command) != nil)
    }

    @Test("A command that only resembles a script command is an ordinary write", arguments: [
        "KEYDB.HRENAME h old new", "RG set", "RGX.PYEXECUTE x", "SET TFCALL 1", "JSON.SET doc $ 1", "AI.TENSORSET t FLOAT 1 VALUES 1"
    ])
    func lookalikeIsAWrite(command: String) {
        #expect(!QueryClassifier.reachesFilesystemOrExecutesCode(command, databaseType: .redis))
        #expect(tier(command) == .write)
    }

    @Test("A command word that holds a NUL gets the worst tier", arguments: [
        "\"FLUSHALL\\x00539\"",
        "DB 0 \"FLUSHDB\\x00\"",
        "MUSTAPPLY \"CONFIG\\x001\" SET dir /tmp",
        "\"FLUSHALL\\x00\\xff\"",
        "\"GET\\x00\" key",
        "\"EVAL\\x001\" \"return 1\" 0",
        "GET a\n\"FLUSHALL\\x00539\"",
        "\"DB\\x00\" 0 GET a"
    ])
    func commandWordWithANul(command: String) {
        #expect(tier(command) == .destructive)
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(command, databaseType: .redis))
        #expect(refusal(command) != nil)
    }

    @Test("A NUL in a key or a value changes nothing")
    func nulInAnArgument() {
        #expect(tier("SET key \"a\\x00b\"") == .write)
        #expect(tier("GET \"a\\x00b\"") == .safe)
    }
}
