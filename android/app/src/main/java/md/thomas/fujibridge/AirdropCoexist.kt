package md.thomas.fujibridge

import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.UUID

/**
 * Clean coexistence with the `razr-airdrop` Magisk module on Motorola Razr 60 Ultra.
 *
 * When `awdlmon0` is active concurrently with `wlan0` on Qualcomm `peach_v2`, EAPOL 4-way
 * handshake frames can be disrupted (`reason=15`). Before joining the camera's temporary
 * Wi-Fi AP, this checks `/data/local/tmp/awdl/state.json`, pauses AirDrop via its rootless
 * file IPC (`/data/local/tmp/awdl/ipc/<id>.req`) if active, and restores the prior mode
 * (`ask` / `auto`) once the transfer finishes or is cancelled.
 *
 * Completely no-op on devices without `razr-airdrop`.
 */
object AirdropCoexist {
    private const val TAG = "FujiAirdrop"
    private val RUN_DIR = File("/data/local/tmp/awdl")
    private val STATE_FILE = File(RUN_DIR, "state.json")
    private val IPC_DIR = File(RUN_DIR, "ipc")
    private const val AIRDROPCTL = "/data/adb/modules/razr-airdrop/bin/airdropctl"

    data class PausedSession(val previousMode: String)

    /**
     * If `razr-airdrop` currently has `awdl_enabled == true`, pauses it (`set-mode off`)
     * and returns a [PausedSession] token so the caller can restore it in `finally`.
     */
    suspend fun pauseIfActive(onLog: (String) -> Unit = {}): PausedSession? = withContext(Dispatchers.IO) {
        val state = readState() ?: return@withContext null
        val awdlEnabled = state.optBoolean("awdl_enabled", false)
        if (!awdlEnabled) return@withContext null

        val mode = state.optString("mode", "").trim()
        val restoreMode = when (mode) {
            "ask", "auto" -> mode
            else -> ""
        }
        onLog("Pausing razr-airdrop (was mode=${mode.ifEmpty { "active" }}) for camera Wi-Fi...")
        Log.i(TAG, "Pausing razr-airdrop (awdl_enabled=true, mode=$mode)")

        val ok = sendCommand("set-mode off")
        if (ok) {
            // Brief settle for peach_v2 monitor interface teardown before wlan0 WPA2 handshake.
            delay(400L)
            onLog("Paused razr-airdrop cleanly")
        } else {
            onLog("Could not pause razr-airdrop automatically; proceeding anyway")
        }

        if (restoreMode.isNotEmpty()) PausedSession(restoreMode) else null
    }

    /** Restores `razr-airdrop` back to its previous `ask` / `auto` mode after Wi-Fi transfer ends. */
    suspend fun restore(session: PausedSession?, onLog: (String) -> Unit = {}) {
        if (session == null || session.previousMode.isEmpty()) return
        withContext(Dispatchers.IO) {
            delay(400L)
            Log.i(TAG, "Restoring razr-airdrop to mode=${session.previousMode}")
            val ok = sendCommand("set-mode ${session.previousMode}")
            if (ok) {
                onLog("Restored razr-airdrop (${session.previousMode})")
            } else {
                onLog("Failed to restore razr-airdrop (${session.previousMode})")
            }
        }
    }

    private fun readState(): JSONObject? {
        return try {
            if (!STATE_FILE.exists() || !STATE_FILE.canRead()) return null
            val text = STATE_FILE.readText().trim()
            if (text.isEmpty()) null else JSONObject(text)
        } catch (e: Throwable) {
            Log.d(TAG, "readState skipped: ${e.message}")
            null
        }
    }

    private suspend fun sendCommand(cmd: String): Boolean {
        if (sendRootlessIpc(cmd)) return true
        return sendViaSu(cmd)
    }

    private suspend fun sendRootlessIpc(cmd: String): Boolean {
        return try {
            if (!IPC_DIR.isDirectory || !IPC_DIR.canWrite()) return false
            val id = "fujibridge-${UUID.randomUUID().toString().take(8)}"
            val tmp = File(IPC_DIR, "$id.tmp")
            val req = File(IPC_DIR, "$id.req")
            val resp = File(IPC_DIR, "$id.resp")
            val rcFile = File(IPC_DIR, "$id.rc")

            tmp.writeText("$cmd\n")
            if (!tmp.renameTo(req)) {
                tmp.delete()
                req.writeText("$cmd\n")
            }

            val deadline = System.currentTimeMillis() + 6_000L
            while (System.currentTimeMillis() < deadline) {
                if (resp.exists()) {
                    val rc = try {
                        rcFile.takeIf { it.exists() }?.readText()?.trim()?.toIntOrNull() ?: 0
                    } catch (_: Throwable) {
                        0
                    }
                    try { resp.delete() } catch (_: Throwable) {}
                    try { rcFile.delete() } catch (_: Throwable) {}
                    Log.d(TAG, "IPC '$cmd' completed rc=$rc")
                    return rc == 0
                }
                delay(150L)
            }
            try { req.delete() } catch (_: Throwable) {}
            Log.w(TAG, "IPC '$cmd' timed out waiting for airdropd")
            false
        } catch (e: Throwable) {
            Log.d(TAG, "IPC '$cmd' failed: ${e.message}")
            false
        }
    }

    private fun sendViaSu(cmd: String): Boolean {
        return try {
            val proc = ProcessBuilder("su", "-c", "$AIRDROPCTL $cmd")
                .redirectErrorStream(true)
                .start()
            val code = proc.waitFor()
            Log.d(TAG, "su airdropctl '$cmd' rc=$code")
            code == 0
        } catch (e: Throwable) {
            Log.d(TAG, "su fallback unavailable: ${e.message}")
            false
        }
    }
}
