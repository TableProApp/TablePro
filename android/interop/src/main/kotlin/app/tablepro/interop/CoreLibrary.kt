package app.tablepro.interop

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.security.KeyChain
import android.system.Os
import java.security.KeyStore
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager
import kotlin.concurrent.thread

/** The native library, and what Android has to give it before the first call (`core/crates/ffi/src/android.rs`). */
internal object CoreLibrary {
    /** Reads a large library from disk, so it never runs on the main thread. */
    fun load(context: Context) {
        val application = context.applicationContext
        // Rust, SQLite and the Excel writer read the variable themselves. Android sets it from 13 on.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) Os.setenv("TMPDIR", application.cacheDir.path, true)
        System.loadLibrary("tablepro_ffi")
        start(application)
        handOverAuthorities()
        val changed = IntentFilter(KeyChain.ACTION_TRUST_STORE_CHANGED)
        application.registerReceiver(TrustStoreReceiver, changed)
    }

    // One at a time, so the last to finish is the last that read the store.
    @Synchronized
    fun handOverAuthorities() {
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        factory.init(null as KeyStore?)
        val authorities =
            factory.trustManagers
                .filterIsInstance<X509TrustManager>()
                .first()
                .acceptedIssuers
        trustAuthorities(Array(authorities.size) { authorities[it].encoded })
    }

    @JvmStatic
    private external fun start(context: Context)

    @JvmStatic
    private external fun trustAuthorities(certificates: Array<ByteArray>): Int
}

private object TrustStoreReceiver : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        val broadcast = goAsync()
        // It is called on the main thread, and the phone's store is over a hundred files.
        thread {
            try {
                CoreLibrary.handOverAuthorities()
            } finally {
                broadcast.finish()
            }
        }
    }
}
