package app.tablepro.query

import androidx.annotation.PluralsRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.browse.text
import app.tablepro.model.query.QueryEntry
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.RowsCut

/** How a run ended that has no rows to show. */
@Composable
internal fun doneText(results: QueryResults): String {
    val sent = results.statements.size
    val changed = results.rowsAffected
    val end =
        when {
            results.isStopped && sent > 1 -> stringResource(R.string.query_stopped_after, results.ended, sent)
            results.isStopped -> stringResource(R.string.query_stopped)
            changed != null -> countText(R.plurals.query_rows_changed, changed)
            sent > 1 -> pluralStringResource(R.plurals.query_statements_ran, sent, sent)
            else -> stringResource(R.string.query_done)
        }
    return "$end · ${results.elapsed.text()}"
}

/** What one statement gave. */
@Composable
internal fun entryText(entry: QueryEntry): String =
    when (entry) {
        is QueryEntry.Rows -> rowsText(entry)
        is QueryEntry.Done -> entry.rowsAffected?.let { countText(R.plurals.query_rows_changed, it) } ?: doneText()
        is QueryEntry.Message -> entry.text
        is QueryEntry.MessagesCut -> countText(R.plurals.query_messages_cut, entry.kept)
        is QueryEntry.Failed -> failureText(entry) ?: stringResource(R.string.query_unknown_write)
        is QueryEntry.TimedOut -> stringResource(R.string.query_timed_out)
        is QueryEntry.Stopped -> stringResource(R.string.query_stopped)
    }

@Composable
private fun doneText() = stringResource(R.string.query_done)

/** How many rows are here, and of how many when the server said. */
@Composable
internal fun rowsText(entry: QueryEntry.Rows): String {
    val total = entry.total
    return when {
        entry.cut == null -> countText(R.plurals.query_rows, entry.count)
        total != null -> stringResource(R.string.query_rows_of, entry.count.text(), total.text())
        else -> countText(R.plurals.query_first_rows, entry.count)
    }
}

/** Why the rows end before the statement's own do. */
@Composable
internal fun cutText(entry: QueryEntry.Rows): String? =
    when (entry.cut) {
        null -> null
        RowsCut.Limit -> countText(R.plurals.query_cut_at_limit, entry.count)
        RowsCut.Size -> countText(R.plurals.query_cut_at_size, entry.count)
    }

@Composable
internal fun countText(
    @PluralsRes words: Int,
    count: Long,
): String = pluralStringResource(words, count.coerceAtMost(Int.MAX_VALUE.toLong()).toInt(), count.text())
