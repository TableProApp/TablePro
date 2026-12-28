package app.tablepro

import android.content.Context
import android.net.ConnectivityManager
import android.os.storage.StorageManager
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import app.tablepro.files.SystemDocuments
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProCore
import app.tablepro.model.background.RunningWrites
import app.tablepro.model.files.AppFiles
import app.tablepro.model.files.DatabaseCopies
import app.tablepro.model.files.Documents
import app.tablepro.model.prompts.PromptQueue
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

    @Provides
    @Singleton
    fun prompts(): PromptQueue = PromptQueue()

    @Provides
    @Singleton
    fun sessions(
        process: CoroutineScope,
        core: Deferred<TableProCore>,
        prompts: PromptQueue,
    ): SessionStore<DatabaseSession> =
        SessionStore(process) { connectionId, database ->
            core.await().sessions.connect(connectionId, prompts.on(connectionId), database)
        }

    @Provides
    @Singleton
    fun signals(
        @ApplicationContext context: Context,
        sessions: SessionStore<DatabaseSession>,
    ): PlatformSignals = PlatformSignals(sessions, context.getSystemService(ConnectivityManager::class.java))

    @Provides
    @Singleton
    fun documents(
        @ApplicationContext context: Context,
    ): Documents = SystemDocuments(context.contentResolver, context.getSystemService(StorageManager::class.java))

    @Provides
    @Singleton
    fun files(
        @ApplicationContext context: Context,
        documents: Documents,
    ): AppFiles =
        AppFiles(lazy { File(context.filesDir, "files") }, lazy { File(context.cacheDir, "staging") }, documents)

    @Provides
    @Singleton
    fun databaseCopies(
        core: Deferred<TableProCore>,
        sessions: SessionStore<DatabaseSession>,
        files: AppFiles,
        documents: Documents,
        writes: RunningWrites,
    ): DatabaseCopies = DatabaseCopies(core, sessions, files, documents, writes)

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
