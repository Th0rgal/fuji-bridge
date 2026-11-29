package md.thomas.fujibridge

import android.Manifest
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {

    companion object {
        private const val ACTION_USB_PERMISSION = "md.thomas.fujibridge.USB_PERMISSION"
    }

    private lateinit var usbManager: UsbManager
    private var usbPollJob: Job? = null

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        FujiTransferEngine.startBleScan()
    }

    private val usbSystemReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> {
                    FujiTransferEngine.onUsbAttached(extractUsbDevice(intent))
                }
                UsbManager.ACTION_USB_DEVICE_DETACHED -> {
                    FujiTransferEngine.onUsbDetached(extractUsbDevice(intent))
                }
            }
        }
    }

    private val usbPermissionReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action != ACTION_USB_PERMISSION) return
            val dev = extractUsbDevice(intent)
            FujiTransferEngine.refreshUsbState(hintDevice = dev)
            val granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
            FujiTransferEngine.appendLog("USB permission", if (granted) "granted" else "denied")
            if (granted) {
                requestOrStartUsbImport()
            } else {
                FujiTransferEngine.setPhase("USB permission denied")
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        usbManager = getSystemService(Context.USB_SERVICE) as UsbManager
        FujiTransferEngine.init(applicationContext)
        FolioSyncBridge.init(applicationContext)

        val sysFilter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        ContextCompat.registerReceiver(this, usbSystemReceiver, sysFilter, ContextCompat.RECEIVER_EXPORTED)

        val permFilter = IntentFilter(ACTION_USB_PERMISSION)
        ContextCompat.registerReceiver(this, usbPermissionReceiver, permFilter, ContextCompat.RECEIVER_NOT_EXPORTED)

        handleUsbIntent(intent)
        requestRuntimePermissions()

        setContent {
            val state by FujiTransferEngine.uiState.collectAsState()
            val likedStems by FolioSyncBridge.likedStems.collectAsState()
            val syncStatus by FolioSyncBridge.syncStatus.collectAsState()
            FujiBridgeTheme {
                FujiBridgeRoot(
                    state = state,
                    likedStems = likedStems,
                    syncStatus = syncStatus,
                    onImportUsb = { requestOrStartUsbImport() },
                    onWakeAndImportWifi = { FujiTransferEngine.startWifiImport() },
                    onCancel = { FujiTransferEngine.cancelActiveTransfer() },
                    onRefresh = { FujiTransferEngine.manualRefresh() },
                    onBackupSettings = { FujiTransferEngine.startBleBackup() },
                    onSelectFormat = { FujiTransferEngine.selectFormat(it) },
                    onSelectSize = { FujiTransferEngine.selectSize(it) },
                    onSelectScope = { FujiTransferEngine.selectScope(it) },
                    onSelectTab = { FujiTransferEngine.selectTab(it) },
                    onToggleLike = { FolioSyncBridge.toggleLike(applicationContext, it) },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        FujiTransferEngine.refreshUsbState()
        FolioSyncBridge.flushPendingAndRefresh(applicationContext)
        usbPollJob?.cancel()
        usbPollJob = lifecycleScope.launch {
            while (isActive) {
                FujiTransferEngine.refreshUsbState()
                delay(1_500L)
            }
        }
    }

    override fun onPause() {
        usbPollJob?.cancel()
        usbPollJob = null
        super.onPause()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleUsbIntent(intent)
    }

    override fun onDestroy() {
        // Never cancel an active transfer here: FujiTransferEngine + TransferService keep
        // importing cleanly in the background even if the user closes or swipes away the UI.
        if (!FujiTransferEngine.isTransferActive()) {
            FujiTransferEngine.stopBleScan()
        }
        try {
            unregisterReceiver(usbSystemReceiver)
        } catch (_: Throwable) {
        }
        try {
            unregisterReceiver(usbPermissionReceiver)
        } catch (_: Throwable) {
        }
        super.onDestroy()
    }

    private fun extractUsbDevice(intent: Intent?): UsbDevice? {
        if (intent == null) return null
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
        }
    }

    private fun handleUsbIntent(intent: Intent?) {
        val dev = extractUsbDevice(intent)
        if (dev != null && dev.vendorId == UsbBridge.FUJIFILM_VID) {
            FujiTransferEngine.appendLog("USB intent", UsbBridge.displayName(dev))
            FujiTransferEngine.refreshUsbState(hintDevice = dev)
        } else {
            FujiTransferEngine.refreshUsbState()
        }
    }

    private fun requestRuntimePermissions() {
        val perms = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                add(Manifest.permission.BLUETOOTH_SCAN)
                add(Manifest.permission.BLUETOOTH_CONNECT)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
        if (perms.isNotEmpty()) {
            permissionLauncher.launch(perms.toTypedArray())
        } else {
            FujiTransferEngine.startBleScan()
        }
    }

    private fun requestOrStartUsbImport() {
        if (FujiTransferEngine.isTransferActive()) return
        val dev = FujiTransferEngine.findFujiUsbDevice() ?: run {
            FujiTransferEngine.manualRefresh()
            return
        }
        if (!FujiTransferEngine.hasUsbPermission(dev)) {
            val pi = PendingIntent.getBroadcast(
                this,
                0,
                Intent(ACTION_USB_PERMISSION).setPackage(packageName),
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            usbManager.requestPermission(dev, pi)
            FujiTransferEngine.setPhase("Grant USB permission on prompt...")
            return
        }
        FujiTransferEngine.startUsbImport(dev)
    }
}
