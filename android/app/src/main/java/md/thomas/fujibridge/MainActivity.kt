package md.thomas.fujibridge

import android.Manifest
import android.annotation.SuppressLint
import android.app.PendingIntent
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.fuji_ffi.AndroidProgressListener
import uniffi.fuji_ffi.FfiCancelToken
import uniffi.fuji_ffi.FfiException
import uniffi.fuji_ffi.bleDownloadBackup
import uniffi.fuji_ffi.bleWakeWifi
import uniffi.fuji_ffi.fujiDefaultHost
import uniffi.fuji_ffi.fujiDefaultPort
import uniffi.fuji_ffi.importOverUsb
import uniffi.fuji_ffi.importOverWifi
import uniffi.fuji_ffi.parseBleAdvert
import uniffi.fuji_ffi.readRecipeFromFile
import java.io.File

class MainActivity : ComponentActivity() {

    companion object {
        private const val TAG = "FujiBridge"
        private const val ACTION_USB_PERMISSION = "md.thomas.fujibridge.USB_PERMISSION"
        private const val FUJIFILM_BLE_COMPANY = 0x04D8
    }

    private lateinit var usbManager: UsbManager
    private lateinit var wifiConnector: WifiConnector

    private var uiState by mutableStateOf(FujiUiState())
    private var discoveredBleDevice: BluetoothDevice? = null
    private var discoveredBleToken: ByteArray? = null
    private var discoveredBleName: String? = null
    private var discoveredBleKind: String? = null
    private var attachedUsbDevice: UsbDevice? = null

    private var activeJob: Job? = null
    private var usbPollJob: Job? = null
    @Volatile private var activeCancelToken: FfiCancelToken? = null
    @Volatile private var activeUsbBridge: UsbBridge? = null
    @Volatile private var activeBleBridge: BleBridge? = null

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        startBleScan()
    }

    private val usbSystemReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> {
                    val dev = extractUsbDevice(intent)
                    appendLog("USB attached", dev?.let { UsbBridge.displayName(it) } ?: "scan")
                    refreshUsbState(hintDevice = dev)
                }
                UsbManager.ACTION_USB_DEVICE_DETACHED -> {
                    val dev = extractUsbDevice(intent)
                    appendLog("USB detached", dev?.let { UsbBridge.displayName(it) } ?: "")
                    if (dev != null && dev.deviceId == attachedUsbDevice?.deviceId) {
                        attachedUsbDevice = null
                    }
                    refreshUsbState()
                }
            }
        }
    }

    private val usbPermissionReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action != ACTION_USB_PERMISSION) return
            val dev = extractUsbDevice(intent)
            refreshUsbState(hintDevice = dev)
            val granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
            appendLog("USB permission", if (granted) "granted" else "denied")
            if (granted) {
                startUsbImport()
            } else {
                uiState = uiState.copy(phase = "USB permission denied")
            }
        }
    }

    private val bleCallback = object : ScanCallback() {
        @SuppressLint("MissingPermission")
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            val record = result.scanRecord ?: return
            val mfg = record.getManufacturerSpecificData(FUJIFILM_BLE_COMPANY) ?: return
            val uuids = record.serviceUuids?.map { it.uuid.toString() } ?: emptyList()
            val advert = parseBleAdvert(mfg, uuids) ?: return
            val dev = result.device
            val name = try { dev.name } catch (_: SecurityException) { null } ?: "Fujifilm ${advert.tag}"
            val bonded = try { dev.bondState == BluetoothDevice.BOND_BONDED } catch (_: SecurityException) { false }
            val isNew = discoveredBleDevice?.address != dev.address || discoveredBleKind != advert.kind
            discoveredBleDevice = dev
            discoveredBleToken = advert.token
            discoveredBleName = name
            discoveredBleKind = advert.kind
            if (isNew) {
                appendLog("BLE seen", "$name (${advert.kind}, bonded=$bonded, addr=${dev.address})")
            }
            updateCameraBanner()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        usbManager = getSystemService(Context.USB_SERVICE) as UsbManager
        wifiConnector = WifiConnector(this)

        val sysFilter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        ContextCompat.registerReceiver(this, usbSystemReceiver, sysFilter, ContextCompat.RECEIVER_EXPORTED)

        val permFilter = IntentFilter(ACTION_USB_PERMISSION)
        ContextCompat.registerReceiver(this, usbPermissionReceiver, permFilter, ContextCompat.RECEIVER_NOT_EXPORTED)

        handleUsbIntent(intent)
        refreshImportedGallery()
        requestRuntimePermissions()

        setContent {
            FujiBridgeTheme {
                FujiBridgeRoot(
                    state = uiState,
                    onImportUsb = { startUsbImport() },
                    onWakeAndImportWifi = { startWifiImport() },
                    onCancel = { cancelActiveTransfer() },
                    onRefresh = { manualRefresh() },
                    onBackupSettings = { startBleBackup() },
                    onSelectFormat = { uiState = uiState.copy(format = it) },
                    onSelectScope = { uiState = uiState.copy(latestScope = it) },
                    onSelectTab = { uiState = uiState.copy(navTab = it) },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refreshUsbState()
        usbPollJob?.cancel()
        usbPollJob = lifecycleScope.launch {
            while (isActive) {
                refreshUsbState()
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
        cancelActiveTransfer()
        stopBleScan()
        wifiConnector.release()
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
            appendLog("USB intent", UsbBridge.displayName(dev))
            refreshUsbState(hintDevice = dev)
        } else {
            refreshUsbState()
        }
    }

    private fun saveDir(): File = File(filesDir, "FujiBridge").apply { mkdirs() }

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
            startBleScan()
        }
    }

    private fun manualRefresh() {
        val attached = UsbBridge.describeAttachedDevices(usbManager)
        if (attached.isEmpty()) {
            appendLog("USB scan", "No USB host devices attached to phone")
        } else {
            attached.forEach { appendLog("USB device", it) }
        }
        refreshUsbState()
        if (!uiState.busy) {
            stopBleScan()
            startBleScan()
            if (!uiState.usbReady) {
                uiState = uiState.copy(
                    phase = if (attached.isEmpty()) {
                        "No USB camera detected. Check cable & camera USB Mode = USB Card Reader."
                    } else {
                        "USB host sees ${attached.size} device(s), none with Fujifilm VID 04CB (see Trace)."
                    },
                )
            }
        }
    }

    private fun refreshUsbState(hintDevice: UsbDevice? = null) {
        val found = UsbBridge.findFujiDevice(usbManager)
            ?: hintDevice?.takeIf { it.vendorId == UsbBridge.FUJIFILM_VID }
        val changed = (found?.deviceId != attachedUsbDevice?.deviceId)
        attachedUsbDevice = found
        if (changed) {
            if (found != null) {
                val perm = usbManager.hasPermission(found)
                appendLog("USB-C ready", "${UsbBridge.displayName(found)} (perm=$perm)")
            } else {
                appendLog("USB-C", "disconnected")
            }
        }
        updateCameraBanner()
    }

    @SuppressLint("MissingPermission")
    private fun updateCameraBanner() {
        val usb = attachedUsbDevice
        val ble = discoveredBleDevice
        val bonded = if (ble != null) {
            try { ble.bondState == BluetoothDevice.BOND_BONDED } catch (_: SecurityException) { false }
        } else {
            false
        }
        val name = when {
            usb != null -> UsbBridge.displayName(usb)
            discoveredBleName != null -> discoveredBleName!!
            else -> "No camera"
        }
        val transport = when {
            usb != null && ble != null -> "USB-C + BLE"
            usb != null -> "USB-C Ready"
            ble != null && bonded -> "BLE Paired"
            ble != null -> "BLE (${discoveredBleKind ?: "ready"})"
            else -> "Idle"
        }
        val idlePhase = if (!uiState.busy && (uiState.phase.startsWith("Plug USB-C") || uiState.phase.startsWith("USB-C ready") || uiState.phase == "Stopped")) {
            when {
                usb != null && usbManager.hasPermission(usb) -> "USB-C connected · tap Import USB"
                usb != null -> "USB-C connected · tap Import USB to allow access"
                ble != null && !bonded -> "Seen over Bluetooth (not paired yet) · or plug USB-C"
                ble != null -> "Ready over Bluetooth · tap Wake & Import Wi-Fi"
                else -> "Plug USB-C or turn on camera Bluetooth"
            }
        } else {
            uiState.phase
        }
        uiState = uiState.copy(
            usbReady = usb != null,
            bleTag = discoveredBleName,
            bleBonded = bonded,
            bleKind = discoveredBleKind,
            cameraName = name,
            transportLabel = transport,
            phase = idlePhase,
        )
    }

    @SuppressLint("MissingPermission")
    private fun startBleScan() {
        val bm = getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager ?: return
        val scanner = bm.adapter?.bluetoothLeScanner ?: return
        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
            .build()
        try {
            scanner.startScan(null, settings, bleCallback)
        } catch (_: SecurityException) {
        }
    }

    @SuppressLint("MissingPermission")
    private fun stopBleScan() {
        val bm = getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager ?: return
        try {
            bm.adapter?.bluetoothLeScanner?.stopScan(bleCallback)
        } catch (_: Throwable) {
        }
    }

    private fun appendLog(title: String, detail: String) {
        val entry = if (detail.isEmpty()) title else "$title: $detail"
        Log.i(TAG, entry)
        try {
            File(filesDir, "trace.log").appendText("${System.currentTimeMillis()} $entry\n")
        } catch (_: Throwable) {
        }
        runOnUiThread {
            uiState = uiState.copy(logs = (listOf(entry) + uiState.logs).take(150))
        }
    }

    private fun Throwable.prettyMessage(): String {
        val raw = when (this) {
            is FfiException.Failed -> detail
            else -> message ?: this::class.simpleName ?: "Unknown error"
        }
        return raw.removePrefix("detail=").trim()
    }

    private fun makeListener(): AndroidProgressListener = object : AndroidProgressListener {
        override fun onProgress(
            index: UInt,
            count: UInt,
            name: String,
            got: ULong,
            total: ULong,
            mbps: Double,
        ) {
            val frac = if (total > 0UL) got.toFloat() / total.toFloat() else 0f
            runOnUiThread {
                uiState = uiState.copy(
                    phase = "Copying $name",
                    progressIndex = index.toInt() + 1,
                    progressCount = count.toInt(),
                    progressFraction = frac,
                    speedMbps = mbps,
                )
            }
            val upd = Intent(this@MainActivity, TransferService::class.java).apply {
                action = TransferService.ACTION_UPDATE
                putExtra(TransferService.EXTRA_TITLE, "Importing ${index.toInt() + 1}/${count.toInt()}")
                putExtra(TransferService.EXTRA_DETAIL, String.format("%s · %.1f MB/s", name, mbps))
            }
            startService(upd)
        }

        override fun onLog(title: String, detail: String) {
            appendLog(title, detail)
        }
    }

    private fun cancelActiveTransfer() {
        if (!uiState.busy && activeJob == null) return
        appendLog("Stop", "Cancelling active transfer and closing camera session")
        activeCancelToken?.cancel()
        activeCancelToken = null
        activeBleBridge?.close()
        activeBleBridge = null
        activeUsbBridge?.let { bridge ->
            lifecycleScope.launch(Dispatchers.IO) {
                bridge.abortNow()
            }
        }
        activeUsbBridge = null
        wifiConnector.release()
        activeJob?.cancel()
        activeJob = null
        endForeground("Stopped")
        startBleScan()
    }

    private fun startUsbImport() {
        if (uiState.busy) return
        val dev: UsbDevice = UsbBridge.findFujiDevice(usbManager) ?: attachedUsbDevice ?: run {
            manualRefresh()
            return
        }
        if (!usbManager.hasPermission(dev)) {
            val pi = PendingIntent.getBroadcast(
                this,
                0,
                Intent(ACTION_USB_PERMISSION).setPackage(packageName),
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            usbManager.requestPermission(dev, pi)
            uiState = uiState.copy(phase = "Grant USB permission on prompt...")
            return
        }

        val token = FfiCancelToken()
        activeCancelToken = token
        val bridge = UsbBridge(usbManager, dev)
        activeUsbBridge = bridge

        activeJob = lifecycleScope.launch {
            beginForeground("USB Import", "Opening PTP session...")
            val dir = saveDir()
            val beforeNames = dir.listFiles()?.map { it.name }?.toSet() ?: emptySet()
            try {
                val result = withContext(Dispatchers.IO) {
                    importOverUsb(
                        usb = bridge,
                        saveDir = dir.absolutePath,
                        latest = uiState.latestScope?.toUInt(),
                        format = uiState.format.apiValue,
                        onlyHandles = null,
                        cancel = token,
                        listener = makeListener(),
                    )
                }
                publishNewFiles(dir, beforeNames)
                endForeground(if (token.isCancelled()) "Stopped" else result.summary)
            } catch (_: CancellationException) {
                endForeground("Stopped")
            } catch (e: Throwable) {
                if (token.isCancelled()) {
                    endForeground("Stopped")
                } else {
                    appendLog("USB error", e.prettyMessage())
                    endForeground("USB failed: ${e.prettyMessage()}")
                }
            } finally {
                withContext(Dispatchers.IO) { bridge.closeSession() }
                if (activeUsbBridge === bridge) activeUsbBridge = null
                if (activeCancelToken === token) activeCancelToken = null
                activeJob = null
            }
        }
    }

    private fun startWifiImport() {
        if (uiState.busy) return
        val token = FfiCancelToken()
        activeCancelToken = token

        activeJob = lifecycleScope.launch {
            beginForeground("Wi-Fi Import", "Waking camera...")
            stopBleScan()
            val dir = saveDir()
            val beforeNames = dir.listFiles()?.map { it.name }?.toSet() ?: emptySet()
            val listener = makeListener()
            var gatt: BleBridge? = null
            var pausedAirdrop: AirdropCoexist.PausedSession? = null
            try {
                val bleDev = discoveredBleDevice
                if (bleDev != null) {
                    gatt = BleBridge(this@MainActivity, bleDev) { status ->
                        appendLog("BLE", status)
                        runOnUiThread { uiState = uiState.copy(phase = status) }
                    }
                    activeBleBridge = gatt
                    val ok = withContext(Dispatchers.IO) { gatt.connect() }
                    if (token.isCancelled()) {
                        endForeground("Stopped")
                        return@launch
                    }
                    if (!ok) {
                        throw IllegalStateException("Could not connect to camera over Bluetooth. Ensure camera is on and nearby.")
                    }
                    val wifi = withContext(Dispatchers.IO) {
                        bleWakeWifi(gatt, discoveredBleToken, listener)
                    }
                    // Keep the BLE link open across Wi-Fi join & transfer (matching XApp & v1-apple):
                    // closing BLE early causes the X100VI to drop or abort its Wi-Fi session.
                    if (token.isCancelled()) {
                        endForeground("Stopped")
                        return@launch
                    }
                    appendLog("BLE kept", "Keeping BLE link open while joining ${wifi.ssid}")
                    pausedAirdrop = AirdropCoexist.pauseIfActive { msg ->
                        appendLog("AirDrop", msg)
                    }
                    delay(500L)
                    uiState = uiState.copy(phase = "Joining camera Wi-Fi ${wifi.ssid}...")
                    val joined = wifiConnector.joinCameraWifi(wifi.ssid, wifi.password) { msg ->
                        appendLog("Wi-Fi", msg)
                    }
                    if (token.isCancelled()) {
                        endForeground("Stopped")
                        return@launch
                    }
                    if (!joined) {
                        throw IllegalStateException("Could not join camera Wi-Fi (${wifi.ssid})")
                    }
                } else {
                    pausedAirdrop = AirdropCoexist.pauseIfActive { msg ->
                        appendLog("AirDrop", msg)
                    }
                    uiState = uiState.copy(phase = "Connecting to camera Wi-Fi (${fujiDefaultHost()})...")
                }

                val result = withContext(Dispatchers.IO) {
                    importOverWifi(
                        host = fujiDefaultHost(),
                        port = fujiDefaultPort(),
                        saveDir = dir.absolutePath,
                        latest = uiState.latestScope?.toUInt(),
                        format = uiState.format.apiValue,
                        resizedSmall = false,
                        onlyHandles = null,
                        cancel = token,
                        listener = listener,
                    )
                }
                publishNewFiles(dir, beforeNames)
                endForeground(if (token.isCancelled()) "Stopped" else result.summary)
            } catch (_: CancellationException) {
                endForeground("Stopped")
            } catch (e: Throwable) {
                if (token.isCancelled()) {
                    endForeground("Stopped")
                } else {
                    appendLog("Wi-Fi error", e.prettyMessage())
                    endForeground("Failed: ${e.prettyMessage()}")
                }
            } finally {
                gatt?.close()
                activeBleBridge = null
                wifiConnector.release()
                if (activeCancelToken === token) activeCancelToken = null
                activeJob = null
                // Restore razr-airdrop even if this coroutine was cancelled via Stop button.
                val toRestore = pausedAirdrop
                if (toRestore != null) {
                    kotlinx.coroutines.withContext(kotlinx.coroutines.NonCancellable) {
                        AirdropCoexist.restore(toRestore) { msg -> appendLog("AirDrop", msg) }
                    }
                }
                startBleScan()
            }
        }
    }

    private fun startBleBackup() {
        if (uiState.busy) return
        val bleDev = discoveredBleDevice ?: run {
            uiState = uiState.copy(backupSummary = "No Fujifilm camera seen over BLE yet")
            return
        }
        activeJob = lifecycleScope.launch {
            uiState = uiState.copy(busy = true, phase = "Reading settings backup over BLE...")
            stopBleScan()
            val gatt = BleBridge(this@MainActivity, bleDev) { status ->
                appendLog("BLE", status)
                runOnUiThread { uiState = uiState.copy(phase = status) }
            }
            activeBleBridge = gatt
            try {
                val connected = withContext(Dispatchers.IO) { gatt.connect() }
                if (!connected) throw IllegalStateException("BLE connect failed")
                val backup = withContext(Dispatchers.IO) { bleDownloadBackup(gatt, makeListener()) }
                val out = File(File(filesDir, "Backups").apply { mkdirs() }, backup.name)
                out.writeBytes(backup.data)
                uiState = uiState.copy(
                    busy = false,
                    phase = "Backup saved",
                    backupSummary = "Saved ${backup.name} (${backup.data.size} bytes)",
                )
            } catch (_: CancellationException) {
                uiState = uiState.copy(busy = false, phase = "Stopped")
            } catch (e: Throwable) {
                uiState = uiState.copy(
                    busy = false,
                    phase = "Backup failed",
                    backupSummary = e.prettyMessage(),
                )
            } finally {
                gatt.close()
                if (activeBleBridge === gatt) activeBleBridge = null
                activeJob = null
                startBleScan()
            }
        }
    }

    private fun beginForeground(title: String, detail: String) {
        uiState = uiState.copy(
            busy = true,
            phase = detail,
            progressIndex = 0,
            progressCount = 0,
            progressFraction = 0f,
            speedMbps = 0.0,
        )
        val intent = Intent(this, TransferService::class.java).apply {
            action = TransferService.ACTION_START
            putExtra(TransferService.EXTRA_TITLE, title)
            putExtra(TransferService.EXTRA_DETAIL, detail)
        }
        ContextCompat.startForegroundService(this, intent)
    }

    private fun endForeground(summary: String) {
        try {
            startService(Intent(this, TransferService::class.java).apply { action = TransferService.ACTION_STOP })
        } catch (_: Throwable) {
        }
        uiState = uiState.copy(
            busy = false,
            phase = summary,
            progressIndex = 0,
            progressCount = 0,
            progressFraction = 0f,
            speedMbps = 0.0,
        )
        refreshImportedGallery()
    }

    private suspend fun publishNewFiles(dir: File, alreadyPublished: Set<String> = emptySet()) =
        withContext(Dispatchers.IO) {
            dir.listFiles()
                ?.filter { it.isFile && !it.name.startsWith(".") && it.name !in alreadyPublished }
                ?.forEach { TransferService.publishToMediaStore(this@MainActivity, it) }
        }

    private fun refreshImportedGallery() {
        val dir = saveDir()
        val files = dir.listFiles()?.filter { it.isFile && !it.name.startsWith(".") } ?: emptyList()
        val grouped = files.groupBy { it.nameWithoutExtension.uppercase() }
        val items = grouped.entries
            .sortedByDescending { it.key }
            .map { (stem, group) ->
                val jpg = group.firstOrNull { it.extension.equals("jpg", true) || it.extension.equals("jpeg", true) }
                val raf = group.firstOrNull { it.extension.equals("raf", true) }
                val recipe = (jpg ?: raf)?.let { readRecipeFromFile(it.absolutePath) }
                val totalBytes = group.sumOf { it.length() }
                ImportedItemUi(
                    stem = stem,
                    hasJpeg = jpg != null,
                    hasRaw = raf != null,
                    film = recipe?.film ?: "",
                    sizeLabel = String.format("%.1f MB", totalBytes / 1_048_576.0),
                )
            }
        uiState = uiState.copy(imported = items)
    }
}
