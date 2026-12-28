package app.tablepro

import android.app.Application
import android.os.StrictMode
import androidx.lifecycle.ProcessLifecycleOwner
import app.tablepro.background.BackgroundQueries
import app.tablepro.interop.TableProCore
import dagger.hilt.android.HiltAndroidApp
import kotlinx.coroutines.Deferred
import javax.inject.Inject

@HiltAndroidApp
class TableProApplication : Application() {
    /** Asked for here so the core starts loading before the first screen needs it. */
    @Inject
    lateinit var core: Deferred<TableProCore>

    @Inject
    lateinit var signals: PlatformSignals

    @Inject
    lateinit var background: BackgroundQueries

    override fun onCreate() {
        super.onCreate()
        if (BuildConfig.DEBUG) StrictMode.enableDefaults()
        signals.follow(ProcessLifecycleOwner.get())
        background.watch()
    }
}
