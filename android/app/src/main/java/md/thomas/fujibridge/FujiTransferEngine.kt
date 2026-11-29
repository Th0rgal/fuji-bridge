package md.thomas.fujibridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.Intent
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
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
import java.util.Collections

/**
 * Process-scoped transfer engine owned by [TransferService] so active USB-C and Wi-Fi imports
 * survive backgrounding, folding/unfolding the Razr, and even swiping [MainActivity] from Recents.
 */
object FujiTransferEngine {

    private const val TAG = "FujiBridge"
    private const val FUJIFILM_BLE_COMPANY = 0x04D8
    private const val NOTIF_THROTTLE_MS = 350L

    private val engineScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _uiState = MutableStateFlow(FujiUiState())
    val uiState: StateFlow<FujiUiState> = _uiState.asStateFlow()

    @Volatile private var appContext: Context? = null
    private var usbManager: UsbManager? = null
    private var wifiConnector: WifiConnector? = null

    private var discoveredBleDevice: BluetoothDevice? = null
    private var discoveredBleToken: ByteArray? = null
    private var discoveredBleName: String? = null
    private var discoveredBleKind: String? = null
    private var attachedUsbDevice: UsbDevice? = null

    private var activeJob: Job? = null
    @Volatile private var activeCancelToken: FfiCancelToken? = null
    @Volatile private var activeUsbBridge: UsbBridge? = null
    @Volatile private var activeBleBridge: BleBridge? = null
    @Volatile private var activeTransportLabel: String = "Wi-Fi"
    @Volatile private var lastNotifUpdateMs: Long = 0L
    @Volatile private var lastNotifFile: String = ""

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

    fun init(context: Context) {
        val app = context.applicationContext
        if (appContext != null) return
        appContext = app
        usbManager = app.getSystemService(Context.USB_SERVICE) as UsbManager
        wifiConnector = WifiConnector(app)
        refreshUsbState()
        refreshImportedGallery()
        // Publish any previously downloaded files that were not yet inserted into MediaStore.
        engineScope.launch(Dispatchers.IO) {
            val dir = File(app.filesDir, "FujiBridge")
            dir.listFiles()
                ?.filter { it.isFile && !it.name.startsWith(".") }
                ?.forEach { TransferService.publishToMediaStore(app, it) }
        }
    }

    fun isTransferActive(): Boolean = activeJob?.isActive == true

    fun saveDir(): File {
        val ctx = requireNotNull(appContext)
        return File(ctx.filesDir, "FujiBridge").apply { mkdirs() }
    }

    fun selectFormat(choice: ImportFormatChoice) {
        _uiState.update { it.copy(format = choice) }
    }

    fun selectSize(choice: ImportSizeChoice) {
        _uiState.update { it.copy(size = choice) }
    }

    fun selectScope(scope: Int?) {
        _uiState.update { it.copy(latestScope = scope) }
    }

    fun selectTab(tab: AndroidNavTab) {
        _uiState.update { it.copy(navTab = tab) }
    }

    fun setPhase(phase: String) {
        _uiState.update { it.copy(phase = phase) }
    }

    fun findFujiUsbDevice(): UsbDevice? {
        val um = usbManager ?: return null
        return UsbBridge.findFujiDevice(um) ?: attachedUsbDevice
    }

    fun hasUsbPermission(dev: UsbDevice): Boolean = usbManager?.hasPermission(dev) == true

    fun onUsbDetached(dev: UsbDevice?) {
        appendLog("USB detached", dev?.let { UsbBridge.displayName(it) } ?: "")
        if (dev != null && dev.deviceId == attachedUsbDevice?.deviceId) {
            attachedUsbDevice = null
        }
        refreshUsbState()
    }

    fun onUsbAttached(dev: UsbDevice?) {
        appendLog("USB attached", dev?.let { UsbBridge.displayName(it) } ?: "scan")
        refreshUsbState(hintDevice = dev)
    }

    fun manualRefresh() {
        val um = usbManager ?: return
        val attached = UsbBridge.describeAttachedDevices(um)
        if (attached.isEmpty()) {
            appendLog("USB scan", "No USB host devices attached to phone")
        } else {
            attached.forEach { appendLog("USB device", it) }
        }
        refreshUsbState()
        if (!_uiState.value.busy) {
            stopBleScan()
            startBleScan()
            if (!_uiState.value.usbReady) {
                _uiState.update {
                    it.copy(
                        phase = if (attached.isEmpty()) {
                            "No USB camera detected. Check cable & camera USB Mode = USB Card Reader."
                        } else {
                            "USB host sees ${attached.size} device(s), none with Fujifilm VID 04CB (see Trace)."
                        },
                    )
                }
            }
        }
    }

    fun refreshUsbState(hintDevice: UsbDevice? = null) {
        val um = usbManager ?: return
        val found = UsbBridge.findFujiDevice(um)
            ?: hintDevice?.takeIf { it.vendorId == UsbBridge.FUJIFILM_VID }
        val changed = (found?.deviceId != attachedUsbDevice?.deviceId)
        attachedUsbDevice = found
        if (changed) {
            if (found != null) {
                val perm = um.hasPermission(found)
                appendLog("USB-C ready", "${UsbBridge.displayName(found)} (perm=$perm)")
            } else {
                appendLog("USB-C", "disconnected")
            }
        }
        updateCameraBanner()
    }

    @SuppressLint("MissingPermission")
    private fun updateCameraBanner() {
        val um = usbManager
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
        _uiState.update { cur ->
            val idlePhase = if (!cur.busy && (
                    cur.phase.startsWith("Plug USB-C") ||
                        cur.phase.startsWith("USB-C") ||
                        cur.phase.startsWith("Seen over Bluetooth") ||
                        cur.phase.startsWith("Ready over Bluetooth") ||
                        cur.phase == "Stopped"
                    )
            ) {
                when {
                    usb != null && um?.hasPermission(usb) == true -> "USB-C connected · tap Import USB"
                    usb != null -> "USB-C connected · tap Import USB to allow access"
                    ble != null && !bonded -> "Seen over Bluetooth (not paired yet) · or plug USB-C"
                    ble != null -> "Ready over Bluetooth · tap Wake & Import Wi-Fi"
                    else -> "Plug USB-C or turn on camera Bluetooth"
                }
            } else {
                cur.phase
            }
            cur.copy(
                usbReady = usb != null,
                bleTag = discoveredBleName,
                bleBonded = bonded,
                bleKind = discoveredBleKind,
                cameraName = name,
                transportLabel = transport,
                phase = idlePhase,
            )
        }
    }

    @SuppressLint("MissingPermission")
    fun startBleScan() {
        val ctx = appContext ?: return
        val bm = ctx.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager ?: return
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
    fun stopBleScan() {
        val ctx = appContext ?: return
        val bm = ctx.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager ?: return
        try {
            bm.adapter?.bluetoothLeScanner?.stopScan(bleCallback)
        } catch (_: Throwable) {
        }
    }

    fun appendLog(title: String, detail: String) {
        val entry = if (detail.isEmpty()) title else "$title: $detail"
        Log.i(TAG, entry)
        appContext?.let { ctx ->
            try {
                File(ctx.filesDir, "trace.log").appendText("${System.currentTimeMillis()} $entry\n")
            } catch (_: Throwable) {
            }
        }
        _uiState.update { cur ->
            cur.copy(logs = (listOf(entry) + cur.logs).take(150))
        }
    }

    private fun Throwable.prettyMessage(): String {
        val raw = when (this) {
            is FfiException.Failed -> detail
            else -> message ?: this::class.simpleName ?: "Unknown error"
        }
        return raw.removePrefix("detail=").trim()
    }

    private fun makeListener(
        dir: File,
        published: MutableSet<String>,
    ): AndroidProgressListener = object : AndroidProgressListener {
        override fun onProgress(
            index: UInt,
            count: UInt,
            name: String,
            got: ULong,
            total: ULong,
            mbps: Double,
        ) {
            val fileFrac = if (total > 0UL) (got.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
            val idx1 = index.toInt() + 1
            val cnt = count.toInt()
            val overallFrac = if (cnt > 0) {
                ((index.toInt() + fileFrac) / cnt.toFloat()).coerceIn(0f, 1f)
            } else {
                fileFrac
            }
            _uiState.update {
                it.copy(
                    phase = "Copying $name",
                    progressIndex = idx1,
                    progressCount = cnt,
                    progressFraction = fileFrac,
                    speedMbps = mbps,
                )
            }
            val now = SystemClock.elapsedRealtime()
            if (name != lastNotifFile || now - lastNotifUpdateMs >= NOTIF_THROTTLE_MS) {
                lastNotifFile = name
                lastNotifUpdateMs = now
                updateForegroundNotification(
                    title = "Fuji Bridge · $idx1/$cnt",
                    detail = String.format("%s · %.1f MB/s", name, mbps),
                    index = idx1,
                    count = cnt,
                    fraction = overallFrac,
                    speedMbps = mbps,
                    fileName = name,
                    phase = "Copying $name",
                    indeterminate = cnt == 0,
                )
            }
        }

        override fun onLog(title: String, detail: String) {
            appendLog(title, detail)
            if (title.startsWith("Saved ") && detail.isNotBlank()) {
                val savedFile = File(dir, detail.trim())
                if (savedFile.isFile && published.add(savedFile.name)) {
                    engineScope.launch(Dispatchers.IO) {
                        appContext?.let { ctx ->
                            TransferService.publishToMediaStore(ctx, savedFile)
                        }
                        refreshImportedGallery()
                    }
                }
            }
        }
    }

    fun cancelActiveTransfer() {
        if (!_uiState.value.busy && activeJob == null) return
        appendLog("Stop", "Cancelling active transfer and closing camera session")
        activeCancelToken?.cancel()
        activeCancelToken = null
        activeBleBridge?.close()
        activeBleBridge = null
        activeUsbBridge?.let { bridge ->
            engineScope.launch(Dispatchers.IO) {
                bridge.abortNow()
            }
        }
        activeUsbBridge = null
        wifiConnector?.release()
        activeJob?.cancel()
        activeJob = null
        endForeground("Stopped")
        startBleScan()
    }

    fun startUsbImport(dev: UsbDevice) {
        val ctx = appContext ?: return
        val um = usbManager ?: return
        if (_uiState.value.busy) return

        val token = FfiCancelToken()
        activeCancelToken = token
        val bridge = UsbBridge(um, dev)
        activeUsbBridge = bridge
        activeTransportLabel = "USB-C"

        val formatApi = _uiState.value.format.apiValue
        val sizeApi = _uiState.value.size.apiValue
        val scope = _uiState.value.latestScope?.toUInt()

        activeJob = engineScope.launch {
            beginForeground("Fuji Bridge · USB-C", "Opening PTP session...", "USB-C")
            val dir = saveDir()
            val published = Collections.synchronizedSet(
                (dir.listFiles()?.map { it.name } ?: emptyList()).toMutableSet(),
            )
            try {
                val result = withContext(Dispatchers.IO) {
                    importOverUsb(
                        usb = bridge,
                        saveDir = dir.absolutePath,
                        latest = scope,
                        format = formatApi,
                        onlyHandles = null,
                        cancel = token,
                        listener = makeListener(dir, published),
                    )
                }
                publishRemainingFiles(ctx, dir, published)
                endForeground(if (token.isCancelled()) "Stopped" else result.summary)
            } catch (_: CancellationException) {
                withContext(NonCancellable) { publishRemainingFiles(ctx, dir, published) }
                endForeground("Stopped")
            } catch (e: Throwable) {
                withContext(NonCancellable) { publishRemainingFiles(ctx, dir, published) }
                if (token.isCancelled()) {
                    endForeground("Stopped")
                } else {
                    appendLog("USB error", e.prettyMessage())
                    endForeground("USB failed: ${e.prettyMessage()}")
                }
            } finally {
                withContext(NonCancellable + Dispatchers.IO) { bridge.closeSession() }
                if (activeUsbBridge === bridge) activeUsbBridge = null
                if (activeCancelToken === token) activeCancelToken = null
                activeJob = null
            }
        }
    }

    fun startWifiImport() {
        val ctx = appContext ?: return
        val connector = wifiConnector ?: return
        if (_uiState.value.busy) return

        val token = FfiCancelToken()
        activeCancelToken = token
        activeTransportLabel = "Wi-Fi"

        val formatApi = _uiState.value.format.apiValue
        val sizeApi = _uiState.value.size.apiValue
        val scope = _uiState.value.latestScope?.toUInt()

        activeJob = engineScope.launch {
            beginForeground("Fuji Bridge · Wi-Fi", "Waking camera...", "Wi-Fi")
            stopBleScan()
            val dir = saveDir()
            val published = Collections.synchronizedSet(
                (dir.listFiles()?.map { it.name } ?: emptyList()).toMutableSet(),
            )
            val listener = makeListener(dir, published)
            var gatt: BleBridge? = null
            var pausedAirdrop: AirdropCoexist.PausedSession? = null
            try {
                val bleDev = discoveredBleDevice
                if (bleDev != null) {
                    gatt = BleBridge(ctx, bleDev) { status ->
                        appendLog("BLE", status)
                        _uiState.update { it.copy(phase = status) }
                        updateForegroundPhase("Fuji Bridge · Wi-Fi", status)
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
                    if (token.isCancelled()) {
                        endForeground("Stopped")
                        return@launch
                    }
                    appendLog("BLE kept", "Keeping BLE link open while joining ${wifi.ssid}")
                    pausedAirdrop = AirdropCoexist.pauseIfActive { msg ->
                        appendLog("AirDrop", msg)
                    }
                    delay(500L)
                    val joinStatus = "Joining camera Wi-Fi ${wifi.ssid}..."
                    _uiState.update { it.copy(phase = joinStatus) }
                    updateForegroundPhase("Fuji Bridge · Wi-Fi", joinStatus)
                    val joined = connector.joinCameraWifi(wifi.ssid, wifi.password) { msg ->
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
                    val directStatus = "Connecting to camera Wi-Fi (${fujiDefaultHost()})..."
                    _uiState.update { it.copy(phase = directStatus) }
                    updateForegroundPhase("Fuji Bridge · Wi-Fi", directStatus)
                }

                updateForegroundPhase("Fuji Bridge · Wi-Fi", "Reading camera card...")
                val result = withContext(Dispatchers.IO) {
                    importOverWifi(
                        host = fujiDefaultHost(),
                        port = fujiDefaultPort(),
                        saveDir = dir.absolutePath,
                        latest = scope,
                        format = formatApi,
                        size = sizeApi,
                        onlyHandles = null,
                        cancel = token,
                        listener = listener,
                    )
                }
                publishRemainingFiles(ctx, dir, published)
                endForeground(if (token.isCancelled()) "Stopped" else result.summary)
            } catch (_: CancellationException) {
                withContext(NonCancellable) { publishRemainingFiles(ctx, dir, published) }
                endForeground("Stopped")
            } catch (e: Throwable) {
                withContext(NonCancellable) { publishRemainingFiles(ctx, dir, published) }
                if (token.isCancelled()) {
                    endForeground("Stopped")
                } else {
                    appendLog("Wi-Fi error", e.prettyMessage())
                    endForeground("Failed: ${e.prettyMessage()}")
                }
            } finally {
                gatt?.close()
                activeBleBridge = null
                connector.release()
                if (activeCancelToken === token) activeCancelToken = null
                activeJob = null
                val toRestore = pausedAirdrop
                if (toRestore != null) {
                    withContext(NonCancellable) {
                        AirdropCoexist.restore(toRestore) { msg -> appendLog("AirDrop", msg) }
                    }
                }
                startBleScan()
            }
        }
    }

    fun startBleBackup() {
        val ctx = appContext ?: return
        if (_uiState.value.busy) return
        val bleDev = discoveredBleDevice ?: run {
            _uiState.update { it.copy(backupSummary = "No Fujifilm camera seen over BLE yet") }
            return
        }
        activeJob = engineScope.launch {
            _uiState.update { it.copy(busy = true, phase = "Reading settings backup over BLE...") }
            stopBleScan()
            val gatt = BleBridge(ctx, bleDev) { status ->
                appendLog("BLE", status)
                _uiState.update { it.copy(phase = status) }
            }
            activeBleBridge = gatt
            try {
                val connected = withContext(Dispatchers.IO) { gatt.connect() }
                if (!connected) throw IllegalStateException("BLE connect failed")
                val backup = withContext(Dispatchers.IO) {
                    bleDownloadBackup(gatt, makeListener(saveDir(), mutableSetOf()))
                }
                val out = File(File(ctx.filesDir, "Backups").apply { mkdirs() }, backup.name)
                out.writeBytes(backup.data)
                _uiState.update {
                    it.copy(
                        busy = false,
                        phase = "Backup saved",
                        backupSummary = "Saved ${backup.name} (${backup.data.size} bytes)",
                    )
                }
            } catch (_: CancellationException) {
                _uiState.update { it.copy(busy = false, phase = "Stopped") }
            } catch (e: Throwable) {
                _uiState.update {
                    it.copy(
                        busy = false,
                        phase = "Backup failed",
                        backupSummary = e.prettyMessage(),
                    )
                }
            } finally {
                gatt.close()
                if (activeBleBridge === gatt) activeBleBridge = null
                activeJob = null
                startBleScan()
            }
        }
    }

    private fun beginForeground(title: String, detail: String, transport: String) {
        lastNotifUpdateMs = 0L
        lastNotifFile = ""
        _uiState.update {
            it.copy(
                busy = true,
                phase = detail,
                progressIndex = 0,
                progressCount = 0,
                progressFraction = 0f,
                speedMbps = 0.0,
            )
        }
        val ctx = appContext ?: return
        val intent = Intent(ctx, TransferService::class.java).apply {
            action = TransferService.ACTION_START
            putExtra(TransferService.EXTRA_TITLE, title)
            putExtra(TransferService.EXTRA_DETAIL, detail)
            putExtra(TransferService.EXTRA_TRANSPORT, transport)
            putExtra(TransferService.EXTRA_PHASE, detail)
            putExtra(TransferService.EXTRA_INDETERMINATE, true)
        }
        ContextCompat.startForegroundService(ctx, intent)
    }

    private fun updateForegroundPhase(title: String, phase: String) {
        updateForegroundNotification(
            title = title,
            detail = phase,
            index = 0,
            count = 0,
            fraction = 0f,
            speedMbps = 0.0,
            fileName = "",
            phase = phase,
            indeterminate = true,
        )
    }

    private fun updateForegroundNotification(
        title: String,
        detail: String,
        index: Int,
        count: Int,
        fraction: Float,
        speedMbps: Double,
        fileName: String,
        phase: String,
        indeterminate: Boolean,
    ) {
        val ctx = appContext ?: return
        val upd = Intent(ctx, TransferService::class.java).apply {
            action = TransferService.ACTION_UPDATE
            putExtra(TransferService.EXTRA_TITLE, title)
            putExtra(TransferService.EXTRA_DETAIL, detail)
            putExtra(TransferService.EXTRA_INDEX, index)
            putExtra(TransferService.EXTRA_COUNT, count)
            putExtra(TransferService.EXTRA_FRACTION, fraction)
            putExtra(TransferService.EXTRA_SPEED_MBPS, speedMbps)
            putExtra(TransferService.EXTRA_FILE, fileName)
            putExtra(TransferService.EXTRA_PHASE, phase)
            putExtra(TransferService.EXTRA_TRANSPORT, activeTransportLabel)
            putExtra(TransferService.EXTRA_INDETERMINATE, indeterminate)
        }
        try {
            ctx.startService(upd)
        } catch (_: Throwable) {
        }
    }

    private fun endForeground(summary: String) {
        appContext?.let { ctx ->
            try {
                ctx.startService(Intent(ctx, TransferService::class.java).apply { action = TransferService.ACTION_STOP })
            } catch (_: Throwable) {
            }
        }
        _uiState.update {
            it.copy(
                busy = false,
                phase = summary,
                progressIndex = 0,
                progressCount = 0,
                progressFraction = 0f,
                speedMbps = 0.0,
            )
        }
        refreshImportedGallery()
        appContext?.let { ctx ->
            FolioSyncBridge.flushPendingAndRefresh(ctx)
        }
    }

    private suspend fun publishRemainingFiles(
        ctx: Context,
        dir: File,
        alreadyPublished: MutableSet<String>,
    ) = withContext(Dispatchers.IO) {
        dir.listFiles()
            ?.filter { it.isFile && !it.name.startsWith(".") && alreadyPublished.add(it.name) }
            ?.forEach { TransferService.publishToMediaStore(ctx, it) }
    }

    fun refreshImportedGallery() {
        val ctx = appContext ?: return
        engineScope.launch(Dispatchers.IO) {
            val dir = File(ctx.filesDir, "FujiBridge").apply { mkdirs() }
            val files = dir.listFiles()?.filter { it.isFile && !it.name.startsWith(".") } ?: emptyList()
            val grouped = files.groupBy { it.nameWithoutExtension.uppercase() }
            val items = grouped.entries
                .sortedByDescending { it.key }
                .map { (stem, group) ->
                    val jpg = group.firstOrNull { it.extension.equals("jpg", true) || it.extension.equals("jpeg", true) }
                    val raf = group.firstOrNull { it.extension.equals("raf", true) }
                    val vid = group.firstOrNull { it.extension.equals("mov", true) || it.extension.equals("mp4", true) }
                    val recipe = (jpg ?: raf)?.let { readRecipeFromFile(it.absolutePath) }
                    val totalBytes = group.sumOf { it.length() }
                    ImportedItemUi(
                        stem = stem,
                        hasJpeg = jpg != null,
                        hasRaw = raf != null,
                        hasVideo = vid != null,
                        film = recipe?.film ?: "",
                        recipeText = recipe?.text ?: "",
                        previewPath = jpg?.absolutePath,
                        sizeLabel = String.format("%.1f MB", totalBytes / 1_048_576.0),
                    )
                }
            _uiState.update { it.copy(imported = items) }
        }
    }
}
