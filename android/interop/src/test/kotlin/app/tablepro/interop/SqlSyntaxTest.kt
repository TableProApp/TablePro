package app.tablepro.interop

import org.junit.Assert.assertEquals
import org.junit.BeforeClass
import org.junit.ClassRule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class SqlSyntaxTest {
    @Test
    fun `every kind of piece is named and placed`() {
        val sql = "SELECT \"tên\", 'Đà 😀' + 1 -- hết"

        assertEquals(
            listOf(
                "SELECT" to SyntaxKind.Keyword,
                "\"tên\"" to SyntaxKind.QuotedIdentifier,
                "," to SyntaxKind.Operator,
                "'Đà 😀'" to SyntaxKind.Text,
                "+" to SyntaxKind.Operator,
                "1" to SyntaxKind.Number,
                "-- hết" to SyntaxKind.Comment,
            ),
            SqlSyntax("sqlite").pieces(sql),
        )
    }

    @Test
    fun `a backslash escapes a quote in MySQL and not in PostgreSQL`() {
        val sql = """SELECT 'a\' || 'b'"""

        assertEquals("""'a\'""", SqlSyntax("postgres").pieces(sql)[1].first)
        assertEquals("""'a\' || '""", SqlSyntax("mysql").pieces(sql)[1].first)
    }

    @Test
    fun `an engine without SQL has no pieces`() {
        assertEquals(0, SqlSyntax("redis").tokens("GET cart:7").size)
        assertEquals(0, SqlSyntax("mongodb").tokens("db.orders.find({})").size)
        assertEquals(0, SqlSyntax("sqlite").tokens("").size)
    }

    private fun SqlSyntax.pieces(sql: String) =
        tokens(sql).let { tokens ->
            List(tokens.size) { sql.substring(tokens.start(it), tokens.end(it)) to tokens.kind(it) }
        }

    private companion object {
        @get:ClassRule
        @JvmStatic
        val storage = TemporaryFolder()

        @BeforeClass
        @JvmStatic
        fun load() {
            hostCore(storage.root)
        }
    }
}
