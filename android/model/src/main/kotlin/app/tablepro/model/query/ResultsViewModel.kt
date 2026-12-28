package app.tablepro.model.query

import androidx.lifecycle.ViewModel
import app.tablepro.model.browse.RowSources
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.StateFlow

/** The page with what one query gave. */
@HiltViewModel(assistedFactory = ResultsViewModel.Factory::class)
public class ResultsViewModel
    @AssistedInject
    constructor(
        @Assisted key: QueryKey,
        queries: QueryStore,
        private val sources: RowSources,
    ) : ViewModel() {
        public val query: StateFlow<QueryState> = queries.query(key).state

        /** The id the page of one row finds [rows] by. */
        public fun sourceOf(rows: QueryRows): String = sources.add(rows.source)

        @AssistedFactory
        public interface Factory {
            public fun create(key: QueryKey): ResultsViewModel
        }
    }
