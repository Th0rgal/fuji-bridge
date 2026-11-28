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
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.fuji_ffi.AndroidProgressListener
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
        private const val ACTION_USB_PERMISSION = "md.thomas.fujibridge.USB_PERMISSION"
        private const val FUJIFILM_BLE_COMPANY = 0x04D8
    }

    private lateinit var usbManager: UsbManager
    private lateinit var wifiConnector: WifiConnector

    private var uiState by mutableStateOf(FujiUiState())
    private var discoveredBleDevice: BluetoothDevice? = null
    private var discoveredBleToken: ByteArray? = null

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {
        startBleScan()
    }

    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED,
                UsbManager.ACTION_USB_DEVICE_DETACHED,
                ACTION_USB_PERMISSION -> refreshUsbState()
            }
        }
    }

    private val bleCallback = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            val record = result.scanRecord ?: return
            val mfg = record.getManufacturerSpecificData(FUJIFILM_BLE_COMPANY) ?: return
            val uuids = record.serviceUuids?.map { it.uuid.toString() } ?: emptyList()
            val advert = parseBleAdvert(mfg, uuids) ?: return
            discoveredBleDevice = result.device
            discoveredBleToken = advert.token
            uiState = uiState.copy(
                cameraName = result.device.name ?: "Fujifilm ${advert.tag}",
                bleTag = advert.tag,
                transportLabel = if (uiState.usbReady) "USB + BLE" else "BLE (${advert.kind})",
            )
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        usbManager = getSystemService(Context.USB_SERVICE) as UsbManager
        wifiConnector = WifiConnector(this)

        val filter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            addAction(ACTION_USB_PERMISSION)
        }
        ContextCompat.registerReceiver(this, usbReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)

        refreshUsbState()
        refreshImportedGallery()
        requestRuntimePermissions()

        setContent {
            FujiBridgeTheme {
                FujiBridgeRoot(
                    state = uiState,
                    onImportUsb = { startUsbImport() },
                    onWakeAndImportWifi = { startWifiImport() },
                    onBackupSettings = { startBleBackup() },
                    onSelectFormat = { uiState = uiState.copy(format = it) },
                    onSelectScope = { uiState = uiState.copy(latestScope = it) },
                    onSelectTab = { uiState = uiState.copy(navTab = it) },
                )
            }
        }
    }

    override fun onDestroy() {
        stopBleScan()
        wifiConnector.release()
        try {
            unregisterReceiver(usbReceiver)
        } catch (_: Throwable) {
        }
        super.onDestroy()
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

    private fun refreshUsbState() {
        val dev = UsbBridge.findFujiDevice(usbManager)
        uiState = uiState.copy(
            usbReady = dev != null,
            cameraName = dev?.productName ?: uiState.cameraName,
            transportLabel = if (dev != null) "USB-C Ready" else if (uiState.bleTag != null) "BLE Ready" else "Idle",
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
            runOnUiThread {
                val entry = if (detail.isEmpty()) title else "$title: $detail"
                uiState = uiState.copy(logs = (listOf(entry) + uiState.logs).take(120))
            }
        }
    }

    private fun startUsbImport() {
        val dev: UsbDevice = UsbBridge.findFujiDevice(usbManager) ?: run {
            uiState = uiState.copy(phase = "No Fujifilm USB camera attached")
            return
        }
        if (!usbManager.hasPermission(dev)) {
            val pi = PendingIntent.getBroadcast(
                this,
                0,
                Intent(ACTION_USB_PERMISSION),
                PendingIntent.FLAG_IMMUTABLE,
            )
            usbManager.requestPermission(dev, pi)
            uiState = uiState.copy(phase = "Grant USB permission on prompt, then tap Import USB")
            return
        }

        lifecycleScope.launch {
            beginForeground("USB Import", "Opening PTP session...")
            val dir = saveDir()
            val bridge = UsbBridge(usbManager, dev)
            val result = withContext(Dispatchers.IO) {
                importOverUsb(
                    usb = bridge,
                    saveDir = dir.absolutePath,
                    latest = uiState.latestScope?.toUInt(),
                    format = uiState.format.apiValue,
                    onlyHandles = null,
                    listener = makeListener(),
                )
            }
            publishNewFiles(dir)
            endForeground(result.summary)
        }
    }

    private fun startWifiImport() {
        lifecycleScope.launch {
            beginForeground("Wi-Fi Import", "Waking camera...")
            val dir = saveDir()
            val listener = makeListener()
            try {
                val bleDev = discoveredBleDevice
                if (bleDev != null) {
                    val gatt = BleBridge(this@MainActivity, bleDev)
                    val ok = withContext(Dispatchers.IO) { gatt.connect() }
                    if (ok) {
                        val wifi = withContext(Dispatchers.IO) {
                            bleWakeWifi(gatt, discoveredBleToken, listener)
                        }
                        gatt.close()
                        uiState = uiState.copy(phase = "Joining ${wifi.ssid}...")
                        wifiConnector.joinCameraWifi(wifi.ssid, wifi.password)
                    }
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
                        listener = listener,
                    )
                }
                publishNewFiles(dir)
                endForeground(result.summary)
            } catch (e: Throwable) {
                endForeground("Failed: ${e.message}")
            } finally {
                wifiConnector.release()
            }
        }
    }

    private fun startBleBackup() {
        val bleDev = discoveredBleDevice ?: run {
            uiState = uiState.copy(backupSummary = "No Fujifilm camera seen over BLE yet")
            return
        }
        lifecycleScope.launch {
            uiState = uiState.copy(busy = true, phase = "Reading settings backup over BLE...")
            val gatt = BleBridge(this@MainActivity, bleDev)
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
            } catch (e: Throwable) {
                uiState = uiState.copy(
                    busy = false,
                    phase = "Backup failed",
                    backupSummary = e.message ?: "Unknown BLE error",
                )
            } finally {
                gatt.close()
            }
        }
    }

    private fun beginForeground(title: String, detail: String) {
        uiState = uiState.copy(busy = true, phase = detail, progressFraction = 0f, speedMbps = 0.0)
        val intent = Intent(this, TransferService::class.java).apply {
            action = TransferService.ACTION_START
            putExtra(TransferService.EXTRA_TITLE, title)
            putExtra(TransferService.EXTRA_DETAIL, detail)
        }
        ContextCompat.startForegroundService(this, intent)
    }

    private fun endForeground(summary: String) {
        startService(Intent(this, TransferService::class.java).apply { action = TransferService.ACTION_STOP })
        uiState = uiState.copy(busy = false, phase = summary)
        refreshImportedGallery()
    }

    private suspend fun publishNewFiles(dir: File) = withContext(Dispatchers.IO) {
        dir.listFiles()
            ?.filter { it.isFile && !it.name.startsWith(".") }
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
