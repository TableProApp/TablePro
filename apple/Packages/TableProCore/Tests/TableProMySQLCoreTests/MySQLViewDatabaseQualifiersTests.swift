import Foundation
import Testing

@testable import TableProMySQLCore

// Bodies as MySQL 8.4.13 and MariaDB 11.4.14 printed them on a session on `tp_vq_src`, beside spellings they did not.
struct MySQLViewDatabaseQualifiersTests {
    private static let header = "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS "

    private func exported(_ body: String, database: String = "tp_vq_src") -> String {
        MySQLViewDatabaseQualifiers.definitionForExport(Self.header + body, view: "v", database: database)
    }

    private func warned(_ body: String, database: String = "tp_vq_src") -> String {
        MySQLViewDatabaseQualifiers.warning(view: "v", database: database) + "\n" + Self.header + body
    }

    @Test("A stored function call loses the view's own database")
    func functionCall() {
        #expect(exported("select `tp_vq_src`.`f`(`t`.`id`) AS `r` from `t`")
            == Self.header + "select `f`(`t`.`id`) AS `r` from `t`")
    }

    @Test("MariaDB's own tables in a view that reads another database lose theirs, and the other keeps its own")
    func crossDatabaseView() {
        let body = "select `f`(`tp_vq_src`.`t`.`id`) AS `r`,`tp_vq_other`.`g`(`tp_vq_other`.`o`.`id`) AS `s` "
            + "from (`tp_vq_src`.`t` join `tp_vq_other`.`o` on(`tp_vq_other`.`o`.`id` = `tp_vq_src`.`t`.`id`))"
        #expect(exported(body) == Self.header
            + "select `f`(`t`.`id`) AS `r`,`tp_vq_other`.`g`(`tp_vq_other`.`o`.`id`) AS `s` "
            + "from (`t` join `tp_vq_other`.`o` on(`tp_vq_other`.`o`.`id` = `t`.`id`))")
    }

    @Test("A body that never puts the database before a name comes back as it is, with no warning")
    func noQualifier() {
        let bodies = [
            "select `f`(`t`.`id`) AS `r` from `t`",
            "select `t`.`id` AS `id`,`tp_vq_other`.`o`.`id` AS `oid` from (`t` join `tp_vq_other`.`o` "
                + "on((`tp_vq_other`.`o`.`id` = `t`.`id`)))",
            "select `t`.`tp_vq_src` AS `tp_vq_src` from `t`",
            "select 'tp_vq_src.t' AS `s`,`t`.`id` AS `id` from `t`",
            "select `a`.`id` AS `id` from (`t` `a` join `tp_vq_other`.`t` `b` on((`a`.`id` = `b`.`id`)))",
        ]
        for body in bodies {
            #expect(exported(body) == Self.header + body)
        }
    }

    @Test("A string literal holding the database's name is left alone")
    func stringLiterals() {
        #expect(exported("select 'tp_vq_src.t' AS `s`,`tp_vq_src`.`f`(`t`.`id`) AS `r` from `t`")
            == Self.header + "select 'tp_vq_src.t' AS `s`,`f`(`t`.`id`) AS `r` from `t`")
        let escaped = #"select 'a\'`tp_vq_src`.`f`(1)' AS `q`,'b''`tp_vq_src`.`g`(1)' AS `d`,'c\\' AS `e`"#
        #expect(exported(escaped) == Self.header + escaped)
    }

    @Test("Under ANSI_QUOTES the server quotes names with double quotes, and the qualifier still goes")
    func ansiQuotes() {
        let mysql = #"CREATE ALGORITHM=UNDEFINED DEFINER="root"@"%" SQL SECURITY DEFINER VIEW "w_func" AS "#
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(
            mysql + #"select "tp_vq_src"."f"("t"."id") AS "r" from "t""#, view: "w_func", database: "tp_vq_src"
        ) == mysql + #"select "f"("t"."id") AS "r" from "t""#)
        let ansi = #"CREATE VIEW "w_cross" AS select "tp_vq_src"."t"."id" AS "id","tp_vq_other"."o"."id" AS "oid" "#
            + #"from ("tp_vq_src"."t" join "tp_vq_other"."o" on("tp_vq_other"."o"."id" = "tp_vq_src"."t"."id"))"#
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(ansi, view: "w_cross", database: "tp_vq_src")
            == #"CREATE VIEW "w_cross" AS select "t"."id" AS "id","tp_vq_other"."o"."id" AS "oid" "#
            + #"from ("t" join "tp_vq_other"."o" on("tp_vq_other"."o"."id" = "t"."id"))"#)
    }

    @Test("A quote doubled inside a name is read as part of it")
    func doubledQuotes() {
        #expect(exported("select `a``b`.`f`(1) AS `r`", database: "a`b") == Self.header + "select `f`(1) AS `r`")
        #expect(exported("select `tp``x`.`f`(1) AS `r`", database: "tp") == Self.header + "select `tp``x`.`f`(1) AS `r`")
        let ansi = #"CREATE VIEW "v" AS select "a""b"."f"(1) AS "r""#
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(ansi, view: "v", database: #"a"b"#)
            == #"CREATE VIEW "v" AS select "f"(1) AS "r""#)
    }

    @Test("The database's name as an alias, a column or a table of its own leaves the body as it is, under a warning")
    func nameInAnotherPosition() {
        let bodies = [
            "select `tp_vq_src`.`id` AS `id` from `t` `tp_vq_src`",
            "select `tp_vq_src`.`id` AS `id` from `tp_vq_src`",
            "select `tp_vq_src`.`f`(`t`.`tp_vq_src`) AS `r` from `t`",
            "select `tp_vq_src`.`f`(1) AS `tp_vq_src`",
            "select `tp_vq_src`.`tp_vq_src`.`id` AS `id` from `tp_vq_src`.`tp_vq_src`",
            "select `tp_vq_src`.`f`(`x`.`tp_vq_src`.`id`) AS `r` from `x`.`tp_vq_src`",
        ]
        for body in bodies {
            #expect(exported(body) == warned(body))
        }
    }

    @Test("A qualifier printed unquoted, spaced or in another case or Unicode form is doubt")
    func looseQualifiers() {
        let unquoted = "CREATE ALGORITHM=UNDEFINED DEFINER=root@`%` SQL SECURITY DEFINER VIEW w_func AS "
            + "select tp_vq_src.f(t.id) AS r from t"
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(unquoted, view: "w_func", database: "tp_vq_src")
            == MySQLViewDatabaseQualifiers.warning(view: "w_func", database: "tp_vq_src") + "\n" + unquoted)
        let bodies = [
            "select tp_vq_src.f(t.`id`) AS r from t",
            "select `tp_vq_src` . `f`(1) AS `r`",
            "select `tp_vq_src`.f(1) AS `r`",
            "select `TP_VQ_SRC`.`f`(1) AS `r`",
            "select `tp_vq_src`.`f`(1) AS `r`,`Tp_Vq_Src`.`g`(1) AS `s`",
        ]
        for body in bodies {
            #expect(exported(body) == warned(body))
        }
        let decomposed = "select `cafe\u{301}`.`f`(1) AS `r`"
        #expect(exported(decomposed, database: "caf\u{E9}") == warned(decomposed, database: "caf\u{E9}"))
    }

    @Test("A function named like one of the server's own keeps its database, under a warning")
    func nativeFunctionName() {
        for body in ["select `tp_vq_src`.`abs`(1) AS `r`,abs(-(1)) AS `b`", "select `tp_vq_src`.`Concat`(1) AS `r`"] {
            #expect(exported(body) == warned(body))
        }
        #expect(exported("select `tp_vq_src`.`abs_total`(1) AS `r`") == Self.header + "select `abs_total`(1) AS `r`")
    }

    @Test("A table name another database or a CTE also holds keeps the body as it is, under a warning")
    func bareNameCollision() {
        let bodies = [
            "select `a`.`id` AS `id`,`b`.`id` AS `bid` from (`tp_vq_src`.`t` `a` join `tp_vq_other`.`t` `b` "
                + "on(`a`.`id` = `b`.`id`))",
            "with `t` as (select 1 AS `id`) select `x`.`id` AS `id` from (`t` join `tp_vq_src`.`t` `x`)",
        ]
        for body in bodies {
            #expect(exported(body) == warned(body))
        }
    }

    @Test("A column alias named like a table, or a column named like a function, takes nothing over")
    func harmlessSameNames() {
        #expect(exported("select count(0) AS `t` from (`tp_vq_src`.`t` join `tp_vq_other`.`o`)")
            == Self.header + "select count(0) AS `t` from (`t` join `tp_vq_other`.`o`)")
        #expect(exported("select `tp_vq_src`.`total`(`t`.`id`) AS `total`,`t`.`total` AS `x` from `t`")
            == Self.header + "select `total`(`t`.`id`) AS `total`,`t`.`total` AS `x` from `t`")
        #expect(exported("select `tp_vq_src`.`t`.`t` AS `t` from `tp_vq_src`.`t`")
            == Self.header + "select `t`.`t` AS `t` from `t`")
    }

    @Test("Code in an executable comment or a hint that names the database is doubt; a plain comment is not")
    func comments() {
        for body in ["select /*!50000 `tp_vq_src`.`f`(1) */ 1 AS `r`", "select /*M!100000 tp_vq_src.f(1) */ 1 AS `r`",
                     "select /*+ BKA(tp_vq_src) */ `tp_vq_src`.`f`(1) AS `r`"] {
            #expect(exported(body) == warned(body))
        }
        #expect(exported("select /* tp_vq_src.f */ `tp_vq_src`.`f`(1) AS `r` -- tp_vq_src.g\n# tp_vq_src.h\n")
            == Self.header + "select /* tp_vq_src.f */ `f`(1) AS `r` -- tp_vq_src.g\n# tp_vq_src.h\n")
    }

    @Test("The definer, the view's name and its column list may match the database; a qualified view name loses it")
    func headerNames() {
        let named = "CREATE ALGORITHM=UNDEFINED DEFINER=`tp_vq_src`@`%` SQL SECURITY DEFINER VIEW `tp_vq_src` "
            + "(`tp_vq_src`) AS "
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(
            named + "select `tp_vq_src`.`f`(1) AS `x`", view: "tp_vq_src", database: "tp_vq_src"
        ) == named + "select `f`(1) AS `x`")
        let qualified = "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `tp_vq_src`.`v` "
            + "(`id`) AS SELECT `tp_vq_src`.`t`.`id` AS `id` FROM `tp_vq_src`.`t`"
        #expect(MySQLViewDatabaseQualifiers.definitionForExport(qualified, view: "v", database: "tp_vq_src")
            == "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` "
            + "(`id`) AS SELECT `t`.`id` AS `id` FROM `t`")
    }

    @Test("A body left open in a quote or a comment cannot be read, so it is doubt")
    func unterminated() {
        for body in ["select 'tp_vq_src.t AS `s`", "select `tp_vq_src`.`f`(1) AS `r", "select /* `tp_vq_src`.`f`(1)",
                     "select 'x AS `s`"] {
            #expect(exported(body) == warned(body))
        }
    }

    @Test("The warning is one line naming the view and the database, whatever line breaks the names hold")
    func warningLine() {
        let view = "v\nDROP TABLE x;\r\u{2028}y\u{85}z\u{0B}"
        let database = "tp\n_vq"
        let body = "select `tp\n_vq`.`abs`(1) AS `r`"
        let output = MySQLViewDatabaseQualifiers.definitionForExport(Self.header + body, view: view, database: database)
        let lines = output.split(omittingEmptySubsequences: false) { $0.isNewline }
        #expect(lines.first.map(String.init) == "-- Warning: view v DROP TABLE x;  y z  may still read from database tp _vq "
            + "after a restore into another database")
        #expect(output.hasSuffix("\n" + Self.header + body))
        #expect(lines.count == 3)
    }
}
