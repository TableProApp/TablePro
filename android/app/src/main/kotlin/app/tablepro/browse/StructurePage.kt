package app.tablepro.browse

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.ListHeading
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.ffi.StructureColumn
import app.tablepro.ffi.StructureForeignKey
import app.tablepro.ffi.StructureIndex
import app.tablepro.ffi.TableStructure
import app.tablepro.grid.rememberCopier
import app.tablepro.model.browse.StructureState

/** What a table is made of, as the core reads it. */
@Composable
internal fun StructurePage(
    state: StructureState,
    onRetry: () -> Unit,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) = when (state) {
    StructureState.Loading -> {
        LoadingPlaceholder(stringResource(R.string.loading), modifier.padding(insets))
    }

    is StructureState.Failed -> {
        ErrorPlaceholder(stringResource(R.string.structure_failed), state.error, onRetry, modifier.padding(insets))
    }

    is StructureState.Loaded -> {
        Parts(state.structure, insets, modifier)
    }
}

@Composable
private fun Parts(
    structure: TableStructure,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    LazyColumn(modifier.fillMaxSize(), contentPadding = insets) {
        item { ListHeading(stringResource(R.string.structure_columns), count = structure.columns.countText()) }
        items(structure.columns, contentType = { "column" }) { ColumnItem(it) }
        if (structure.indexes.isNotEmpty()) {
            item { ListHeading(stringResource(R.string.structure_indexes), count = structure.indexes.countText()) }
            items(structure.indexes, contentType = { "index" }) { IndexItem(it) }
        }
        if (structure.foreignKeys.isNotEmpty()) {
            item {
                ListHeading(stringResource(R.string.structure_foreign_keys), count = structure.foreignKeys.countText())
            }
            items(structure.foreignKeys, contentType = { "foreign key" }) { ForeignKeyItem(it) }
        }
        structure.ddl?.let { sql ->
            item {
                ListHeading(stringResource(R.string.structure_definition))
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) { Sql(sql) }
            }
        }
    }
}

@Composable
private fun ColumnItem(column: StructureColumn) {
    val default = column.defaultValue.takeUnless { column.generated }
    val facts =
        listOfNotNull(
            stringResource(R.string.structure_not_null).takeIf { !column.nullable && !column.primaryKey },
            stringResource(R.string.structure_auto_increment).takeIf { column.autoIncrement },
            stringResource(R.string.structure_generated).takeIf { column.generated },
            default?.let { stringResource(R.string.structure_default, it) },
            column.comment?.takeIf(String::isNotEmpty),
        )
    ListItem(
        supportingContent = { Lines(listOf(column.typeName) + facts) },
        trailingContent = {
            if (column.primaryKey) {
                Icon(painterResource(R.drawable.ic_key), stringResource(R.string.structure_primary_key))
            }
        },
    ) { Text(column.name) }
}

@Composable
private fun IndexItem(index: StructureIndex) {
    val facts =
        listOfNotNull(
            index.keys.joinToString(),
            when {
                index.primary -> stringResource(R.string.structure_primary_key)
                index.unique -> stringResource(R.string.structure_unique)
                else -> null
            },
            index.predicate?.let { stringResource(R.string.structure_where, it) },
        )
    ListItem(supportingContent = { Lines(facts) }) { Text(index.name) }
}

@Composable
private fun ForeignKeyItem(key: StructureForeignKey) {
    val table = listOfNotNull(key.refSchema, key.refTable).joinToString(".")
    val facts =
        listOfNotNull(
            stringResource(
                R.string.structure_references,
                key.columns.joinToString(),
                table,
                key.refColumns.joinToString(),
            ),
            key.onDelete?.let { stringResource(R.string.structure_on_delete, it) },
            key.onUpdate?.let { stringResource(R.string.structure_on_update, it) },
        )
    ListItem(supportingContent = { Lines(facts) }) { Text(key.name) }
}

@Composable
private fun Lines(lines: List<String>) = Column { lines.forEach { Text(it) } }

/** A statement to read, to select from and to copy. */
@Composable
internal fun Sql(
    sql: String,
    modifier: Modifier = Modifier,
) {
    val copier = rememberCopier()
    Column(modifier.fillMaxWidth()) {
        SelectionContainer {
            Text(sql, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyMedium)
        }
        TextButton(onClick = { copier.copyText(sql) }, Modifier.align(Alignment.End)) {
            Text(stringResource(R.string.definition_copy))
        }
    }
}

private fun List<*>.countText() = size.toLong().text()
