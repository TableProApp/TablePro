package app.tablepro

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.PromptReply
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.model.query.QueryStore
import app.tablepro.model.session.SessionStore
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import java.io.File
import javax.inject.Singleton

/** What the process has one of. */
@Module
@InstallIn(SingletonComponent::class)
object TableProModule {
    @Provides
    @Singleton
    fun processScope(): CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    @Provides
    @Singleton
    fun core(
        @ApplicationContext context: Context,
        process: CoroutineScope,
    ): Deferred<TableProCore> = process.async { TableProCore.start(context, BuildConfig.VERSION_NAME) }

    /** No dialog asks yet, so a connect that has a question fails instead of waiting for an answer. */
    @Provides
    fun prompter(): Prompter = Prompter { PromptReply.Dismissed }

    @Provides
    @Singleton
    fun sessions(
        process: CoroutineScope,
        core: Deferred<TableProCore>,
        prompter: Prompter,
    ): SessionStore<DatabaseSession> =
        SessionStore(process) { connectionId, database ->
            core.await().sessions.connect(connectionId, prompter, database)
        }

    @Provides
    @Singleton
    fun queries(
        process: CoroutineScope,
        core: Deferred<TableProCore>,
        sessions: SessionStore<DatabaseSession>,
    ): QueryStore = QueryStore(process, core, sessions)

    /** What this device alone remembers. Everything else is in the core. */
    @Provides
    @Singleton
    fun settings(
        @ApplicationContext context: Context,
        process: CoroutineScope,
    ): DataStore<Preferences> =
        PreferenceDataStoreFactory.create(scope = process) { File(context.filesDir, "settings.preferences_pb") }
}
