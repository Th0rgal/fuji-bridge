package md.thomas.fujibridge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume

/**
 * Joins the Fujifilm camera temporary Wi-Fi access point via Android's [WifiNetworkSpecifier]
 * and binds the process network so Rust's `TcpLink` (`192.168.0.1:55740`) never falls back to 5G.
 */
class WifiConnector(context: Context) {
    private val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
    private var activeCallback: ConnectivityManager.NetworkCallback? = null

    suspend fun joinCameraWifi(ssid: String, password: String, timeoutMs: Long = 30_000L): Boolean {
        release()
        val specifier = WifiNetworkSpecifier.Builder()
            .setSsid(ssid)
            .apply {
                if (password.isNotEmpty()) setWpa2Passphrase(password)
            }
            .build()

        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .setNetworkSpecifier(specifier)
            .build()

        return withTimeoutOrNull(timeoutMs) {
            suspendCancellableCoroutine { cont ->
                val cb = object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        cm.bindProcessToNetwork(network)
                        if (cont.isActive) cont.resume(true)
                    }

                    override fun onUnavailable() {
                        if (cont.isActive) cont.resume(false)
                    }

                    override fun onLost(network: Network) {
                        cm.bindProcessToNetwork(null)
                    }
                }
                activeCallback = cb
                cm.requestNetwork(request, cb)
                cont.invokeOnCancellation { release() }
            }
        } ?: run {
            release()
            false
        }
    }

    fun release() {
        cm.bindProcessToNetwork(null)
        activeCallback?.let {
            try {
                cm.unregisterNetworkCallback(it)
            } catch (_: Throwable) {
            }
        }
        activeCallback = null
    }
}
