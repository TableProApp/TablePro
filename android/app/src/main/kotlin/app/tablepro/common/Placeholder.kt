package app.tablepro.common

import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.interop.TableProException
import kotlinx.coroutines.delay
import kotlin.time.Duration.Companion.milliseconds

/** What a screen says when it has no content, with the one thing to do about it. [more] goes below that. */
@Composable
fun Placeholder(
    @DrawableRes icon: Int,
    title: String,
    modifier: Modifier = Modifier,
    body: String? = null,
    actionLabel: String? = null,
    onAction: () -> Unit = {},
    more: @Composable () -> Unit = {},
) {
    CenteredColumn(modifier) {
        Icon(
            painterResource(icon),
            contentDescription = null,
            modifier = Modifier.size(48.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(
            title,
            modifier = Modifier.semantics { heading() },
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.titleLarge,
        )
        if (body != null) {
            Text(
                body,
                modifier = Modifier.widthIn(max = 480.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        if (actionLabel != null) {
            Button(onClick = onAction) { Text(actionLabel) }
        }
        more()
    }
}

/** [title] says what failed, and [errorDetails] why. */
@Composable
fun ErrorPlaceholder(
    title: String,
    error: TableProException,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    more: @Composable () -> Unit = {},
) {
    Placeholder(
        icon = R.drawable.ic_error,
        title = title,
        modifier = modifier,
        body = errorDetails(error),
        actionLabel = stringResource(R.string.retry),
        onAction = onRetry,
        more = more,
    )
}

/** Says nothing at first: most waits are over by then, and a spinner that only flashes is worse than none. */
@Composable
fun LoadingPlaceholder(
    label: String,
    modifier: Modifier = Modifier,
) {
    var isSlow by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(SLOW)
        isSlow = true
    }
    CenteredColumn(modifier) {
        if (isSlow) CircularProgressIndicator(Modifier.semantics { contentDescription = label })
    }
}

@Composable
private fun CenteredColumn(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Column(
        // A long server message at a large font size needs to scroll.
        modifier = modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) { content() }
}

private val SLOW = 200.milliseconds
