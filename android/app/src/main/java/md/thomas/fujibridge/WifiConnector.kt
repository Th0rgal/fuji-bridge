package md.thomas.fujibridge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import android.util.Log
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume

/**
 * Joins the Fujifilm camera temporary Wi-Fi access point via Android's [WifiNetworkSpecifier]
 * and binds the process network so Rust's `TcpLink` (`192.168.0.1:55740`) never falls back to 5G.
 */
class WifiConnector(context: Context) {
    companion object {
        private const val TAG = "FujiWifi"
    }

    private val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
    private var activeCallback: ConnectivityManager.NetworkCallback? = null

    suspend fun joinCameraWifi(
        ssid: String,
        password: String,
        timeoutMs: Long = 45_000L,
        onLog: (String) -> Unit = {},
    ): Boolean {
        release()
        Log.d(TAG, "joinCameraWifi ssid='$ssid' passLen=${password.length}")
        onLog("Requesting Wi-Fi '$ssid' (passLen=${password.length})")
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
                        Log.d(TAG, "onAvailable network=$network for '$ssid'")
                        onLog("Joined Wi-Fi '$ssid'")
                        cm.bindProcessToNetwork(network)
                        if (cont.isActive) cont.resume(true)
                    }

                    override fun onUnavailable() {
                        Log.w(TAG, "onUnavailable for '$ssid'")
                        onLog("Wi-Fi '$ssid' unavailable / rejected")
                        if (cont.isActive) cont.resume(false)
                    }

                    override fun onLost(network: Network) {
                        Log.w(TAG, "onLost network=$network for '$ssid'")
                        cm.bindProcessToNetwork(null)
                    }
                }
                activeCallback = cb
                cm.requestNetwork(request, cb)
                cont.invokeOnCancellation { release() }
            }
        } ?: run {
            Log.w(TAG, "joinCameraWifi timed out after ${timeoutMs}ms for '$ssid'")
            onLog("Timed out waiting to join '$ssid'")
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
