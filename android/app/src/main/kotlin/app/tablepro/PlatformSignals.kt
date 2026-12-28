package app.tablepro

import android.net.ConnectivityManager
import android.net.Network
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import app.tablepro.interop.DatabaseSession
import app.tablepro.model.session.SessionStore

/**
 * Tells the open connections what only Android knows. A server drops a phone that slept or changed from Wi-Fi to mobile
 * data, and without this the first anyone hears of it is a statement that hangs.
 */
class PlatformSignals(
    private val sessions: SessionStore<DatabaseSession>,
    private val connectivity: ConnectivityManager,
) : ConnectivityManager.NetworkCallback(),
    DefaultLifecycleObserver {
    /** [lifecycle] is the whole app's, in front of people or not. */
    fun follow(lifecycle: LifecycleOwner) {
        lifecycle.lifecycle.addObserver(this)
        // The callback says nothing while there is no network, so the start is asked for.
        sessions.reachability(connectivity.activeNetwork != null)
        connectivity.registerDefaultNetworkCallback(this)
    }

    override fun onStart(owner: LifecycleOwner) = sessions.checkConnections()

    override fun onAvailable(network: Network) {
        sessions.reachability(true)
        // Another network, and every connection went out through the last one.
        sessions.checkConnections()
    }

    override fun onLost(network: Network) {
        sessions.reachability(false)
        // Android closes the sockets of a network that is gone, so this shows it now and not at the next statement.
        sessions.checkConnections()
    }
}
