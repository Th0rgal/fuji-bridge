package md.thomas.fujibridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.os.PowerManager
import android.provider.MediaStore
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import java.io.File

/**
 * `connectedDevice` Foreground Service keeping Razr CPU/Wi-Fi/USB alive across folded-screen
 * and swiped-away background imports, publishing saved `.JPG` / `.RAF` files to
 * `Pictures/Fuji Bridge` via MediaStore, and exposing live progress metadata + a Stop action
 * for the notification shade and Monolith's Dynamic Island.
 */
class TransferService : Service() {

    companion object {
        private const val CHANNEL_ID = "fuji_bridge_transfer"
        private const val NOTIF_ID = 4401
        const val ACTION_START = "md.thomas.fujibridge.START_TRANSFER"
        const val ACTION_UPDATE = "md.thomas.fujibridge.UPDATE_TRANSFER"
        const val ACTION_STOP = "md.thomas.fujibridge.STOP_TRANSFER"
        const val ACTION_CANCEL = "md.thomas.fujibridge.CANCEL_TRANSFER"

        const val EXTRA_TITLE = "title"
        const val EXTRA_DETAIL = "detail"
        const val EXTRA_INDEX = "fuji_index"
        const val EXTRA_COUNT = "fuji_count"
        const val EXTRA_FRACTION = "fuji_fraction"
        const val EXTRA_SPEED_MBPS = "fuji_speed_mbps"
        const val EXTRA_FILE = "fuji_file"
        const val EXTRA_PHASE = "fuji_phase"
        const val EXTRA_TRANSPORT = "fuji_transport"
        const val EXTRA_INDETERMINATE = "fuji_indeterminate"
        const val EXTRA_ACTIVE = "fuji_active"

        fun publishToMediaStore(context: Context, file: File) {
            if (!file.exists() || !file.isFile) return
            val ext = file.extension.lowercase()
            val (collection, mime, relPath) = when (ext) {
                "jpg", "jpeg" -> Triple(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    "image/jpeg",
                    "Pictures/Fuji Bridge",
                )
                "raf" -> Triple(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    "image/x-fuji-raf",
                    "Pictures/Fuji Bridge",
                )
                "mov" -> Triple(
                    MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
                    "video/quicktime",
                    "Movies/Fuji Bridge",
                )
                "mp4" -> Triple(
                    MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
                    "video/mp4",
                    "Movies/Fuji Bridge",
                )
                else -> Triple(
                    MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                    "application/octet-stream",
                    "Download/Fuji Bridge",
                )
            }
            val resolver = context.contentResolver
            // Avoid duplicates if already published to MediaStore.
            try {
                resolver.query(
                    collection,
                    arrayOf(MediaStore.MediaColumns._ID),
                    "${MediaStore.MediaColumns.DISPLAY_NAME} = ? AND ${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?",
                    arrayOf(file.name, "$relPath%"),
                    null,
                )?.use { c ->
                    if (c.moveToFirst()) return
                }
            } catch (_: Throwable) {
            }

            fun insertInto(targetCollection: android.net.Uri, targetMime: String, targetPath: String): Boolean {
                val values = ContentValues().apply {
                    put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
                    put(MediaStore.MediaColumns.MIME_TYPE, targetMime)
                    put(MediaStore.MediaColumns.RELATIVE_PATH, targetPath)
                    put(MediaStore.MediaColumns.IS_PENDING, 1)
                }
                val uri = try {
                    resolver.insert(targetCollection, values)
                } catch (_: Throwable) {
                    null
                } ?: return false
                return try {
                    resolver.openOutputStream(uri)?.use { out ->
                        file.inputStream().use { input -> input.copyTo(out) }
                    }
                    values.clear()
                    values.put(MediaStore.MediaColumns.IS_PENDING, 0)
                    resolver.update(uri, values, null, null)
                    true
                } catch (_: Throwable) {
                    try { resolver.delete(uri, null, null) } catch (_: Throwable) {}
                    false
                }
            }

            if (!insertInto(collection, mime, relPath) && collection != MediaStore.Downloads.EXTERNAL_CONTENT_URI) {
                // Fallback for RAW/non-standard MIME types rejected by MediaStore.Images on some ROMs.
                insertInto(MediaStore.Downloads.EXTERNAL_CONTENT_URI, "application/octet-stream", "Download/Fuji Bridge")
            }
        }
    }

    private var wakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        FujiTransferEngine.init(applicationContext)
        val nm = getSystemService(NotificationManager::class.java)
        val ch = NotificationChannel(
            CHANNEL_ID,
            "Fuji Bridge Transfers",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            setShowBadge(false)
        }
        nm.createNotificationChannel(ch)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_CANCEL -> {
                FujiTransferEngine.cancelActiveTransfer()
                releaseWakeLock()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
            ACTION_STOP -> {
                releaseWakeLock()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
            ACTION_UPDATE -> {
                val nm = getSystemService(NotificationManager::class.java)
                nm.notify(NOTIF_ID, buildNotification(intent))
            }
            else -> {
                acquireWakeLock()
                val fgsType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
                } else {
                    0
                }
                ServiceCompat.startForeground(this, NOTIF_ID, buildNotification(intent), fgsType)
            }
        }
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Keep running in foreground if an import is actively in progress!
        if (!FujiTransferEngine.isTransferActive()) {
            stopSelf()
        }
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        releaseWakeLock()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun buildNotification(intent: Intent?): Notification {
        val title = intent?.getStringExtra(EXTRA_TITLE) ?: "Fuji Bridge"
        val detail = intent?.getStringExtra(EXTRA_DETAIL) ?: "Transferring from camera"
        val index = intent?.getIntExtra(EXTRA_INDEX, 0) ?: 0
        val count = intent?.getIntExtra(EXTRA_COUNT, 0) ?: 0
        val fraction = intent?.getFloatExtra(EXTRA_FRACTION, 0f) ?: 0f
        val speedMbps = intent?.getDoubleExtra(EXTRA_SPEED_MBPS, 0.0) ?: 0.0
        val fileName = intent?.getStringExtra(EXTRA_FILE).orEmpty()
        val phase = intent?.getStringExtra(EXTRA_PHASE) ?: detail
        val transport = intent?.getStringExtra(EXTRA_TRANSPORT) ?: "Wi-Fi"
        val indeterminate = intent?.getBooleanExtra(EXTRA_INDETERMINATE, count == 0) ?: (count == 0)

        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

        val stopIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, TransferService::class.java).apply { action = ACTION_CANCEL },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

        val islandExtras = Bundle().apply {
            putBoolean(EXTRA_ACTIVE, true)
            putInt(EXTRA_INDEX, index)
            putInt(EXTRA_COUNT, count)
            putFloat(EXTRA_FRACTION, fraction)
            putDouble(EXTRA_SPEED_MBPS, speedMbps)
            putString(EXTRA_FILE, fileName)
            putString(EXTRA_PHASE, phase)
            putString(EXTRA_TRANSPORT, transport)
            putBoolean(EXTRA_INDETERMINATE, indeterminate)
        }

        val maxProgress = 1000
        val curProgress = (fraction.coerceIn(0f, 1f) * maxProgress).toInt()

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(title)
            .setContentText(detail)
            .setContentIntent(openIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setProgress(maxProgress, curProgress, indeterminate)
            .addAction(android.R.drawable.ic_menu_close_clear_cancel, "Stop", stopIntent)
            .addExtras(islandExtras)
            .build()
    }

    private fun acquireWakeLock() {
        if (wakeLock?.isHeld == true) return
        val pm = getSystemService(POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "FujiBridge:Transfer").apply {
            acquire(20 * 60 * 1000L)
        }
    }

    private fun releaseWakeLock() {
        try {
            if (wakeLock?.isHeld == true) wakeLock?.release()
        } catch (_: Throwable) {
        } finally {
            wakeLock = null
        }
    }
}
