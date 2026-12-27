package app.tablepro.connections

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.interop.Environment

/** What a connection is for, as an icon and a word. Production stands out, so nobody takes it for another. */
@Composable
fun EnvironmentLabel(
    environment: Environment,
    modifier: Modifier = Modifier,
) {
    val icon = environment.icon ?: return
    val colors = MaterialTheme.colorScheme
    val isProduction = environment == Environment.Production
    Surface(
        modifier,
        shape = MaterialTheme.shapes.small,
        color = if (isProduction) colors.errorContainer else colors.surfaceContainerHighest,
        contentColor = if (isProduction) colors.onErrorContainer else colors.onSurfaceVariant,
    ) {
        Row(
            Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(icon), contentDescription = null, Modifier.size(16.dp))
            Text(stringResource(environment.label), style = MaterialTheme.typography.labelMedium)
        }
    }
}

val Environment.label: Int
    @StringRes get() =
        when (this) {
            Environment.None -> R.string.environment_none
            Environment.Production -> R.string.environment_production
            Environment.Staging -> R.string.environment_staging
            Environment.Development -> R.string.environment_development
            Environment.Local -> R.string.environment_local
        }

private val Environment.icon: Int?
    @DrawableRes get() =
        when (this) {
            Environment.None -> null
            Environment.Production -> R.drawable.ic_shield
            Environment.Staging -> R.drawable.ic_science
            Environment.Development -> R.drawable.ic_code
            Environment.Local -> R.drawable.ic_home_storage
        }
