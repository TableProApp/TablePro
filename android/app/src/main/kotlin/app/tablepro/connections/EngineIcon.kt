package app.tablepro.connections

import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.model.connections.ConnectionColor
import app.tablepro.theme.ConnectionTint
import app.tablepro.theme.label
import app.tablepro.theme.tint

/** An engine's icon on the connection's color. A screen reader says the color, and the engine is in the text beside it. */
@Composable
fun EngineIcon(
    engineId: String,
    color: ConnectionColor?,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
) {
    val tint =
        color?.tint()
            ?: ConnectionTint(
                MaterialTheme.colorScheme.secondaryContainer,
                MaterialTheme.colorScheme.onSecondaryContainer,
            )
    Surface(modifier.size(size), shape = CircleShape, color = tint.ground, contentColor = tint.content) {
        Box(contentAlignment = Alignment.Center) {
            Icon(
                painterResource(engineIcon(engineId)),
                contentDescription = color?.let { stringResource(it.label) },
                modifier = Modifier.size(size * 0.55f),
            )
        }
    }
}

// android/scripts/engine-icons.py writes one for each engine of the core.
@DrawableRes
private fun engineIcon(engineId: String): Int =
    when (engineId) {
        "bigquery" -> R.drawable.ic_engine_bigquery
        "bigtable" -> R.drawable.ic_engine_bigtable
        "cassandra" -> R.drawable.ic_engine_cassandra
        "clickhouse" -> R.drawable.ic_engine_clickhouse
        "cloudflared1" -> R.drawable.ic_engine_cloudflared1
        "cloudflarer2sql" -> R.drawable.ic_engine_cloudflarer2sql
        "duckdb" -> R.drawable.ic_engine_duckdb
        "elasticsearch" -> R.drawable.ic_engine_elasticsearch
        "etcd" -> R.drawable.ic_engine_etcd
        "firestore" -> R.drawable.ic_engine_firestore
        "influxdb" -> R.drawable.ic_engine_influxdb
        "kafka" -> R.drawable.ic_engine_kafka
        "libsql" -> R.drawable.ic_engine_libsql
        "mongodb" -> R.drawable.ic_engine_mongodb
        "mssql" -> R.drawable.ic_engine_mssql
        "mysql" -> R.drawable.ic_engine_mysql
        "neo4j" -> R.drawable.ic_engine_neo4j
        "oracle" -> R.drawable.ic_engine_oracle
        "postgres" -> R.drawable.ic_engine_postgres
        "qdrant" -> R.drawable.ic_engine_qdrant
        "redis" -> R.drawable.ic_engine_redis
        "snowflake" -> R.drawable.ic_engine_snowflake
        "spanner" -> R.drawable.ic_engine_spanner
        "sqlite" -> R.drawable.ic_engine_sqlite
        "starrocks" -> R.drawable.ic_engine_starrocks
        "surrealdb" -> R.drawable.ic_engine_surrealdb
        "trino" -> R.drawable.ic_engine_trino
        "typesense" -> R.drawable.ic_engine_typesense
        "weaviate" -> R.drawable.ic_engine_weaviate
        else -> R.drawable.ic_database
    }

/** Takes the icon's place on a row that is selected. */
@Composable
fun SelectedMark(modifier: Modifier = Modifier) {
    Surface(modifier.size(40.dp), shape = CircleShape, color = MaterialTheme.colorScheme.primary) {
        Box(contentAlignment = Alignment.Center) {
            Icon(painterResource(R.drawable.ic_check), contentDescription = null)
        }
    }
}
