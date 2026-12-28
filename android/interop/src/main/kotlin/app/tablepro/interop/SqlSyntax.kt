package app.tablepro.interop

import com.sun.jna.Native

/** What a piece of SQL is, in the order the core numbers them. */
public enum class SyntaxKind {
    Identifier,
    Keyword,
    Text,
    QuotedIdentifier,
    Number,
    Comment,
    Operator,
    Punctuation,
}

/** The pieces of a text, in order and without the space between them. Places count in the text's own characters. */
public class SyntaxTokens internal constructor(
    private val packed: IntArray,
    public val size: Int,
) {
    public fun start(index: Int): Int = packed[index * FIELDS]

    public fun end(index: Int): Int = start(index) + packed[index * FIELDS + 1]

    public fun kind(index: Int): SyntaxKind = SyntaxKind.entries[packed[index * FIELDS + 2]]

    internal companion object {
        const val FIELDS = 3
    }
}

/** How the engine of one connection reads SQL. It asks no server, so it works without a connection. */
public class SqlSyntax(
    driverId: String,
) {
    // The codes of `tablepro_syntax_tokens`.
    private val grammar =
        when (driverId) {
            "postgres" -> 0
            "mysql" -> 1
            "redis" -> 8
            "mongodb" -> 9
            else -> 2
        }

    /** Takes time that grows with [sql], so not on the main thread. */
    public fun tokens(sql: String): SyntaxTokens {
        val units = ShortArray(sql.length) { sql[it].code.toShort() }
        // Every token covers a character, so there are no more than those.
        val packed = IntArray(units.size * SyntaxTokens.FIELDS)
        val size = SyntaxAbi.tablepro_syntax_tokens(grammar, ENGINE_ESCAPES, units, units.size, packed, units.size)
        return SyntaxTokens(packed, size)
    }

    private companion object {
        /** Whether a backslash escapes in a string is the engine's own default. */
        const val ENGINE_ESCAPES = 2
    }
}

/** The part of `core/crates/ffi/src/window_abi.rs` that reads SQL. */
private object SyntaxAbi {
    init {
        Native.register(SyntaxAbi::class.java, "tablepro_ffi")
    }

    @JvmStatic
    @Suppress("ktlint:standard:function-naming")
    external fun tablepro_syntax_tokens(
        grammar: Int,
        backslashEscapes: Int,
        text: ShortArray,
        textLength: Int,
        tokens: IntArray,
        capacity: Int,
    ): Int
}
