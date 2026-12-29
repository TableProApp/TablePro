package app.tablepro.query

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomAppBarDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FlexibleBottomAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.background.NotificationsAsk
import app.tablepro.common.BarButton
import app.tablepro.common.ErrorNotice
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Notice
import app.tablepro.common.NoticeAction
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.ProgressLine
import app.tablepro.common.errorDetails
import app.tablepro.common.hasHardwareKeyboard
import app.tablepro.common.isCrampedByKeyboard
import app.tablepro.common.windowShortcuts
import app.tablepro.interop.TableProException
import app.tablepro.model.query.DraftState
import app.tablepro.model.query.NotificationsAskedViewModel
import app.tablepro.model.query.QueryEntry
import app.tablepro.model.query.QueryRange
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.QueryState
import app.tablepro.model.query.QueryUiState
import app.tablepro.model.query.QueryViewModel
import app.tablepro.model.query.TransactionUiState
import app.tablepro.model.query.TransactionViewModel
import kotlinx.coroutines.launch

/**
 * Where a query is written and run. [database] is the one picked in the window, where a query begins. [isWide] puts Run
 * in the app bar, since no thumb holds a wide window. [onBack] is null beside the list it was opened from.
 */
@Composable
fun QueryScreen(
    place: Place,
    database: String?,
    isWide: Boolean,
    onBack: (() -> Unit)?,
    onShowResults: () -> Unit,
    areResultsShown: Boolean,
    viewModel: QueryViewModel,
    transactions: TransactionViewModel,
    asked: NotificationsAskedViewModel,
    text: QueryText,
    modifier: Modifier = Modifier,
) {
    val wasAsked by asked.wasAsked.collectAsStateWithLifecycle()
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val transaction by transactions.uiState.collectAsStateWithLifecycle()
    (uiState.draft as? DraftState.Ready)?.let { LaunchedEffect(it) { text.start(it, viewModel::textChanged) } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { viewModel.saveDraft() }
    val keyboard = LocalSoftwareKeyboardController.current
    val run = { range: QueryRange ->
        text.field?.let {
            text.runs()
            viewModel.run(it.text, range, database)
        }
        Unit
    }
    QueryScreen(
        place = place.copy(database = uiState.query.database ?: database ?: uiState.database),
        uiState = uiState,
        transaction = transaction,
        text = text,
        isWide = isWide,
        areResultsShown = areResultsShown,
        actions =
            QueryActions(
                onBack = onBack,
                onShowResults = {
                    // In a high window they open below the text, where the keyboard would cover them.
                    keyboard?.hide()
                    onShowResults()
                },
                run =
                    RunActions(
                        onRun = {
                            text.field?.selection?.let { run(QueryRange.Selection(it.start, it.end)) }
                        },
                        onRunAll = { run(QueryRange.Everything) },
                        onStop = viewModel::stop,
                    ),
                onConfirm = viewModel::confirm,
                onDismissQuestion = viewModel::dismissQuestion,
                onDismissFailure = viewModel::dismissFailure,
                onStartOver = viewModel::startOver,
                onArrivalShown = viewModel::arrivalShown,
                onAnswerNotifications = asked::answered,
                transaction =
                    TransactionActions(transactions::end, transactions::endShown, transactions::dismissFailure),
                reader =
                    remember(viewModel) {
                        SqlReader(viewModel::tokens) { sql, caret ->
                            viewModel.statementAt(sql, caret)?.let { TextRange(it.start.toInt(), it.end.toInt()) }
                        }
                    },
            ),
        modifier = modifier,
        wasAskedForNotifications = wasAsked,
    )
}

/** What a person can do with a query, and what its text field asks. */
class QueryActions(
    val onBack: (() -> Unit)? = null,
    val onShowResults: () -> Unit = {},
    val run: RunActions = RunActions(),
    val onConfirm: () -> Unit = {},
    val onDismissQuestion: () -> Unit = {},
    val onDismissFailure: () -> Unit = {},
    val onStartOver: () -> Unit = {},
    val onArrivalShown: () -> Unit = {},
    val onAnswerNotifications: () -> Unit = {},
    val transaction: TransactionActions = TransactionActions(),
    val reader: SqlReader = SqlReader({ null }, { _, _ -> null }),
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun QueryScreen(
    place: Place,
    uiState: QueryUiState,
    transaction: TransactionUiState,
    text: QueryText,
    isWide: Boolean,
    areResultsShown: Boolean,
    actions: QueryActions,
    modifier: Modifier = Modifier,
    wasAskedForNotifications: Boolean = true,
) {
    val snackbar = remember { SnackbarHostState() }
    val query = uiState.query
    val field = text.field
    Arrival(uiState.arrived, text, actions, snackbar)
    TransactionEnd(transaction.ended, actions.transaction.onEndShown, snackbar)

    val canRun = field != null && field.text.isNotBlank()
    val areKeysShown = WindowInsets.isImeVisible && !hasHardwareKeyboard()
    // The title makes room for the text then, and Run goes to the keys.
    val isCramped = isCrampedByKeyboard()
    val hasRunAtTop = isWide && !isCramped
    Scaffold(
        modifier = modifier.windowShortcuts(actions.run::onKey),
        topBar = {
            if (isCramped) return@Scaffold
            PageBar(stringResource(R.string.query_title), place = place, onBack = actions.onBack) {
                if (query.results != null && !areResultsShown) {
                    BarButton(R.drawable.ic_table, stringResource(R.string.query_show_results), actions.onShowResults)
                }
                if (hasRunAtTop) RunButtons(query.running, canRun, actions.run, Modifier.padding(horizontal = 8.dp))
            }
        },
        bottomBar = {
            if (field != null && (!hasRunAtTop || areKeysShown)) {
                EditorBar(field, areKeysShown, isLow = isCramped) {
                    if (!hasRunAtTop) RunButtons(query.running, canRun, actions.run)
                }
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
        contentWindowInsets = WindowInsets.safeDrawing,
    ) { insets ->
        Column(Modifier.padding(insets).consumeWindowInsets(insets).fillMaxSize()) {
            TransactionBar(transaction, actions.transaction)
            query.lost?.let { LossNotice(it, actions.onDismissFailure) }
            val draft = uiState.draft
            when {
                draft is DraftState.Unreadable -> UnreadableDraft(draft.error, actions.onStartOver)
                field == null -> LoadingPlaceholder(stringResource(R.string.loading))
                else -> Editor(field, text, query, actions, areResultsShown)
            }
            // Below the text, so it does not move from under a finger.
            query.running?.let { NotificationsAsk(it, wasAskedForNotifications, actions.onAnswerNotifications) }
        }
    }
    RunDialog(uiState.question, actions.onConfirm, actions.onDismissQuestion)
}

/** What a run that just ended does: rows and messages open their page, and a number is said in passing. */
@Composable
private fun Arrival(
    arrived: QueryResults?,
    text: QueryText,
    actions: QueryActions,
    snackbar: SnackbarHostState,
) {
    // It lives on when what arrived is cleared, and so does the message.
    val scope = rememberCoroutineScope()
    val currentActions by rememberUpdatedState(actions)
    if (arrived == null) return
    val done = doneText(arrived)
    LaunchedEffect(arrived) {
        when {
            arrived.failure != null -> arrived.failure?.placeOrStart?.let(text::showError)
            arrived.hasSomethingToRead -> currentActions.onShowResults()
            else -> scope.launch { snackbar.showSnackbar(done) }
        }
        currentActions.onArrivalShown()
    }
}

@Composable
private fun ColumnScope.Editor(
    field: TextFieldState,
    text: QueryText,
    query: QueryState,
    actions: QueryActions,
    areResultsShown: Boolean,
) {
    val focus = remember { FocusRequester() }
    var wasOpened by rememberSaveable { mutableStateOf(false) }
    val hasKeyboard = hasHardwareKeyboard()
    LaunchedEffect(field) {
        // There is nothing to read in a new query, so the keyboard comes at once. A real one is there to type on.
        if (hasKeyboard || (!wasOpened && field.text.isEmpty())) focus.requestFocus()
        wasOpened = true
    }
    val results = query.results?.takeIf { query.running == null && it !== text.closedError }
    val error = results?.failure
    val place = (error as? QueryEntry.Failed)?.place?.takeIf { error.isStillIn(field.text) }
    // Among several statements the start of the failed one helps when the server names no place in it.
    val shown = place ?: error?.statement?.start?.takeIf { results.statements.size > 1 && error.isStillIn(field.text) }
    Box(Modifier.weight(1f)) {
        SqlField(
            field,
            actions.reader,
            Modifier.fillMaxSize().focusRequester(focus),
            error = place?.let { wordAt(field.text, it) },
        )
        if (query.running != null) ProgressLine(stringResource(R.string.query_running))
    }
    Column(Modifier.heightIn(max = 240.dp).verticalScroll(rememberScrollState())) {
        query.failure?.let {
            ErrorNotice(stringResource(R.string.query_not_started), it, onClose = actions.onDismissFailure)
        }
        if (error != null) {
            RunError(
                results,
                error,
                line = shown?.let { at -> field.text.take(at).count { it == '\n' } + 1 },
                onShow = {
                    shown?.let(field::moveTo)
                    focus.requestFocus()
                },
                onShowResults = actions.onShowResults.takeIf { results.hasSomethingToRead && !areResultsShown },
                onClose = { text.closedError = results },
            )
        }
    }
}

@Composable
private fun RunError(
    results: QueryResults,
    error: QueryEntry,
    line: Int?,
    onShow: () -> Unit,
    onShowResults: (() -> Unit)?,
    onClose: () -> Unit,
) = Notice(
    title = failureTitle(results, error, line),
    body = failureBody(results, error),
    color = MaterialTheme.colorScheme.errorContainer,
) {
    if (onShowResults != null) NoticeAction(stringResource(R.string.query_show_results), onClick = onShowResults)
    if (line != null) NoticeAction(stringResource(R.string.query_go_to_line, line), onClick = onShow)
    NoticeAction(stringResource(R.string.close), onClick = onClose)
}

/** Above the keyboard while it is open, else at the bottom of the window. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun EditorBar(
    field: TextFieldState,
    hasSymbols: Boolean,
    isLow: Boolean,
    run: @Composable () -> Unit,
) = FlexibleBottomAppBar(
    modifier = Modifier.imePadding(),
    // As low as a finger still finds its buttons.
    expandedHeight = if (isLow) 48.dp else BottomAppBarDefaults.FlexibleBottomAppBarHeight,
    contentPadding = PaddingValues(horizontal = 8.dp),
    horizontalArrangement = Arrangement.spacedBy(8.dp),
) {
    EditKeys(field, hasSymbols, Modifier.weight(1f).align(Alignment.CenterVertically))
    run()
}

@Composable
private fun UnreadableDraft(
    error: TableProException,
    onStartOver: () -> Unit,
) = Placeholder(
    icon = R.drawable.ic_error,
    title = stringResource(R.string.query_unreadable),
    body = stringResource(R.string.query_unreadable_body) + "\n\n" + errorDetails(error),
    actionLabel = stringResource(R.string.query_start_over),
    onAction = onStartOver,
)

/** Says once how a transaction ended. */
@Composable
internal fun TransactionEnd(
    ended: Boolean?,
    onShow: () -> Unit,
    snackbar: SnackbarHostState,
) {
    // As in Arrival.
    val scope = rememberCoroutineScope()
    if (ended == null) return
    val words =
        stringResource(if (ended) R.string.transaction_committed else R.string.transaction_rolled_back)
    val currentOnShow by rememberUpdatedState(onShow)
    LaunchedEffect(ended) {
        // What the run before said has been read, and would hold this back for seconds.
        snackbar.currentSnackbarData?.dismiss()
        scope.launch { snackbar.showSnackbar(words) }
        currentOnShow()
    }
}

/** Whether there is more than a number to say. */
internal val QueryResults.hasSomethingToRead: Boolean
    get() = entries.any { it is QueryEntry.Rows || it is QueryEntry.Message }

private val QueryEntry.placeOrStart: Int get() = (this as? QueryEntry.Failed)?.place ?: statement.start

/** The text around a failed statement may have changed, but where it stands and what it says has not. */
private fun QueryEntry.isStillIn(text: CharSequence) = text.startsWith(statement.text, statement.start)

private fun wordAt(
    text: CharSequence,
    place: Int,
): TextRange {
    var end = place
    while (end < text.length && (text[end].isLetterOrDigit() || text[end] == '_')) end++
    return TextRange(place.coerceAtMost(text.length), maxOf(end, place + 1).coerceAtMost(text.length))
}
