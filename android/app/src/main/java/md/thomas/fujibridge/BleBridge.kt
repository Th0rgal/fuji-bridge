package md.thomas.fujibridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothProfile
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.util.Log
import androidx.core.content.ContextCompat
import uniffi.fuji_ffi.AndroidGattBridge
import uniffi.fuji_ffi.FfiException
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Serialized Android BLE GATT client implementing UniFFI [AndroidGattBridge].
 * Enforces one in-flight GATT operation at a time, prevents duplicate service discovery,
 * coordinates Android SMP bonding before reading encrypted Fuji characteristics,
 * and supports instant cancellation without leaking BluetoothGatt clients.
 */
@SuppressLint("MissingPermission")
class BleBridge(
    private val context: Context,
    private val device: BluetoothDevice,
    private val onStatus: (String) -> Unit = {},
) : AndroidGattBridge {

    companion object {
        private const val TAG = "FujiBle"
        private val CCCD_UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
        private const val SECURE_STATUS_UUID = "f557d96b-8284-4667-8793-b971c1deca2a"
        private const val OP_TIMEOUT_SEC = 15L
        private const val BOND_TIMEOUT_SEC = 45L
    }

    private val opLock = ReentrantLock()
    private val characteristics = ConcurrentHashMap<String, BluetoothGattCharacteristic>()
    private val valueQueues = ConcurrentHashMap<String, LinkedBlockingQueue<ByteArray>>()

    private val closed = AtomicBoolean(false)
    private val discoveryStarted = AtomicBoolean(false)
    private val servicesReady = AtomicBoolean(false)

    @Volatile private var gatt: BluetoothGatt? = null
    @Volatile private var connectLatch = CountDownLatch(1)
    @Volatile private var connectedOk = false
    @Volatile private var lastConnectStatus = 0

    @Volatile private var pendingLatch: CountDownLatch? = null
    @Volatile private var pendingStatus: Int = BluetoothGatt.GATT_FAILURE
    @Volatile private var pendingBytes: ByteArray = ByteArray(0)

    @Volatile private var bondLatch: CountDownLatch? = null

    private val callback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            Log.d(TAG, "onConnectionStateChange status=$status newState=$newState")
            if (closed.get()) return
            if (status == BluetoothGatt.GATT_SUCCESS && newState == BluetoothProfile.STATE_CONNECTED) {
                if (discoveryStarted.compareAndSet(false, true)) {
                    if (!g.requestMtu(517)) {
                        g.discoverServices()
                    }
                }
            } else {
                lastConnectStatus = status
                connectedOk = false
                connectLatch.countDown()
                pendingStatus = if (status != 0) status else BluetoothGatt.GATT_FAILURE
                pendingLatch?.countDown()
            }
        }

        override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
            Log.d(TAG, "onMtuChanged mtu=$mtu status=$status")
            if (closed.get()) return
            // Guard against Android firing onMtuChanged twice on the same connection.
            if (!servicesReady.get()) {
                g.discoverServices()
            }
        }

        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
            Log.d(TAG, "onServicesDiscovered status=$status services=${g.services.size}")
            if (closed.get()) return
            // Ignore duplicate onSearchComplete callbacks once services are already populated.
            if (!servicesReady.compareAndSet(false, true)) return
            characteristics.clear()
            if (status == BluetoothGatt.GATT_SUCCESS) {
                for (svc in g.services) {
                    for (ch in svc.characteristics) {
                        characteristics[ch.uuid.toString().lowercase(Locale.ROOT)] = ch
                    }
                }
                connectedOk = true
            }
            connectLatch.countDown()
        }

        override fun onCharacteristicRead(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
            status: Int,
        ) {
            pendingStatus = status
            pendingBytes = value
            pendingLatch?.countDown()
        }

        @Deprecated("Deprecated in API 33")
        override fun onCharacteristicRead(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            status: Int,
        ) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                pendingStatus = status
                @Suppress("DEPRECATION")
                pendingBytes = characteristic.value ?: ByteArray(0)
                pendingLatch?.countDown()
            }
        }

        override fun onCharacteristicWrite(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            status: Int,
        ) {
            pendingStatus = status
            pendingLatch?.countDown()
        }

        override fun onDescriptorWrite(
            g: BluetoothGatt,
            descriptor: BluetoothGattDescriptor,
            status: Int,
        ) {
            pendingStatus = status
            pendingLatch?.countDown()
        }

        override fun onCharacteristicChanged(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
        ) {
            val key = characteristic.uuid.toString().lowercase(Locale.ROOT)
            valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }.offer(value)
        }

        @Deprecated("Deprecated in API 33")
        override fun onCharacteristicChanged(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
        ) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                val key = characteristic.uuid.toString().lowercase(Locale.ROOT)
                @Suppress("DEPRECATION")
                val v = characteristic.value ?: ByteArray(0)
                valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }.offer(v)
            }
        }
    }

    fun connect(timeoutSeconds: Long = 15L): Boolean {
        close()
        closed.set(false)
        discoveryStarted.set(false)
        servicesReady.set(false)
        connectLatch = CountDownLatch(1)
        connectedOk = false
        lastConnectStatus = 0
        onStatus("Connecting Bluetooth to ${device.name ?: device.address}...")
        gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
        val ok = connectLatch.await(timeoutSeconds, TimeUnit.SECONDS) && connectedOk && !closed.get()
        if (!ok) {
            Log.w(TAG, "connect failed ok=$ok connectedOk=$connectedOk status=$lastConnectStatus")
            close()
        }
        return ok
    }

    fun close() {
        closed.set(true)
        connectLatch.countDown()
        pendingLatch?.countDown()
        bondLatch?.countDown()
        val g = gatt
        gatt = null
        try {
            g?.disconnect()
            g?.close()
        } catch (_: Throwable) {
        } finally {
            characteristics.clear()
        }
    }

    /**
     * Fujifilm X100VI fw >= 1.31 protects SECURE_STATUS with BLE MITM encryption.
     * On Android 14/15, calling readCharacteristic() on an unbonded device silently stalls
     * until SMP bonding finishes. Explicitly trigger and await bonding with clear UI guidance.
     */
    private fun ensureBondedIfNeeded() {
        if (device.bondState == BluetoothDevice.BOND_BONDED) return
        if (closed.get()) throw FfiException.Failed("Cancelled")

        Log.d(TAG, "Device not bonded (state=${device.bondState}); initiating BLE bond")
        onStatus("Confirm 6-digit Bluetooth pairing code on phone & camera...")

        val latch = CountDownLatch(1)
        bondLatch = latch
        var finalState = device.bondState

        val receiver = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context?, intent: Intent?) {
                if (intent?.action != BluetoothDevice.ACTION_BOND_STATE_CHANGED) return
                val d = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE)
                }
                if (d?.address != device.address) return
                val state = intent.getIntExtra(BluetoothDevice.EXTRA_BOND_STATE, BluetoothDevice.BOND_NONE)
                Log.d(TAG, "Bond state changed: $state")
                finalState = state
                if (state == BluetoothDevice.BOND_BONDED || state == BluetoothDevice.BOND_NONE) {
                    latch.countDown()
                }
            }
        }

        val filter = IntentFilter(BluetoothDevice.ACTION_BOND_STATE_CHANGED)
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_EXPORTED)
        try {
            if (device.bondState == BluetoothDevice.BOND_NONE) {
                if (!device.createBond()) {
                    Log.w(TAG, "createBond() returned false; continuing to GATT read")
                    return
                }
            }
            latch.await(BOND_TIMEOUT_SEC, TimeUnit.SECONDS)
        } finally {
            bondLatch = null
            try {
                context.unregisterReceiver(receiver)
            } catch (_: Throwable) {
            }
        }

        if (closed.get()) throw FfiException.Failed("Cancelled")
        if (finalState == BluetoothDevice.BOND_BONDED || device.bondState == BluetoothDevice.BOND_BONDED) {
            onStatus("Paired! Waiting for camera to settle...")
            // Let Android's BLE encryption setup & camera's "Pairing Complete" dialog settle.
            Thread.sleep(1_200)
        } else {
            throw FfiException.Failed("Bluetooth pairing was not completed. Put camera in Pairing mode or connect USB-C.")
        }
    }

    override fun hasCharacteristic(uuid: String): Boolean =
        characteristics.containsKey(uuid.lowercase(Locale.ROOT))

    override fun readCharacteristic(uuid: String): ByteArray = opLock.withLock {
        if (closed.get()) throw FfiException.Failed("Cancelled")
        val key = uuid.lowercase(Locale.ROOT)
        if (key == SECURE_STATUS_UUID) {
            ensureBondedIfNeeded()
        }
        val g = gatt ?: throw FfiException.Failed("BLE not connected")
        val ch = characteristics[key]
            ?: throw FfiException.Failed("Missing characteristic $uuid")
        val latch = CountDownLatch(1)
        pendingLatch = latch
        pendingStatus = BluetoothGatt.GATT_FAILURE
        pendingBytes = ByteArray(0)

        if (!g.readCharacteristic(ch)) {
            throw FfiException.Failed("BLE read rejected ($uuid)")
        }
        if (!latch.await(OP_TIMEOUT_SEC, TimeUnit.SECONDS)) {
            throw FfiException.Failed("Camera did not respond over Bluetooth (timeout)")
        }
        if (closed.get()) throw FfiException.Failed("Cancelled")
        checkGattStatus(pendingStatus, "read $uuid")
        pendingBytes
    }

    override fun writeCharacteristic(uuid: String, value: ByteArray) = opLock.withLock {
        if (closed.get()) throw FfiException.Failed("Cancelled")
        val g = gatt ?: throw FfiException.Failed("BLE not connected")
        val ch = characteristics[uuid.lowercase(Locale.ROOT)]
            ?: throw FfiException.Failed("Missing characteristic $uuid")
        val latch = CountDownLatch(1)
        pendingLatch = latch
        pendingStatus = BluetoothGatt.GATT_FAILURE

        val ok = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            g.writeCharacteristic(ch, value, BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT) ==
                BluetoothGatt.GATT_SUCCESS
        } else {
            @Suppress("DEPRECATION")
            ch.value = value
            @Suppress("DEPRECATION")
            g.writeCharacteristic(ch)
        }
        if (!ok) throw FfiException.Failed("BLE write rejected ($uuid)")
        if (!latch.await(OP_TIMEOUT_SEC, TimeUnit.SECONDS)) {
            throw FfiException.Failed("BLE write timed out ($uuid)")
        }
        if (closed.get()) throw FfiException.Failed("Cancelled")
        checkGattStatus(pendingStatus, "write $uuid")
    }

    override fun subscribeCharacteristic(uuid: String, isIndication: Boolean) = opLock.withLock {
        if (closed.get()) return
        val g = gatt ?: return
        val key = uuid.lowercase(Locale.ROOT)
        val ch = characteristics[key] ?: return
        valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }
        g.setCharacteristicNotification(ch, true)
        val cccd = ch.getDescriptor(CCCD_UUID) ?: return
        val props = ch.properties
        val supportsIndicate = (props and BluetoothGattCharacteristic.PROPERTY_INDICATE) != 0
        val supportsNotify = (props and BluetoothGattCharacteristic.PROPERTY_NOTIFY) != 0
        if (!supportsIndicate && !supportsNotify) return
        val payload = when {
            isIndication && supportsIndicate -> BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
            !isIndication && supportsNotify -> BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
            supportsIndicate -> BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
            else -> BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
        }
        val latch = CountDownLatch(1)
        pendingLatch = latch
        pendingStatus = BluetoothGatt.GATT_FAILURE
        val started = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            g.writeDescriptor(cccd, payload) == BluetoothGatt.GATT_SUCCESS
        } else {
            @Suppress("DEPRECATION")
            cccd.value = payload
            @Suppress("DEPRECATION")
            g.writeDescriptor(cccd)
        }
        if (started) {
            latch.await(OP_TIMEOUT_SEC, TimeUnit.SECONDS)
        }
    }

    override fun nextValue(uuid: String, timeoutMs: ULong): ByteArray? {
        if (closed.get()) return null
        val key = uuid.lowercase(Locale.ROOT)
        val q = valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }
        return q.poll(timeoutMs.toLong(), TimeUnit.MILLISECONDS)
    }

    private fun checkGattStatus(status: Int, label: String) {
        if (status == BluetoothGatt.GATT_SUCCESS) return
        if (status == BluetoothGatt.GATT_INSUFFICIENT_ENCRYPTION ||
            status == BluetoothGatt.GATT_INSUFFICIENT_AUTHENTICATION ||
            status == 137
        ) {
            device.createBond()
            throw FfiException.Failed("PAIRING_PENDING ($label status=$status)")
        }
        throw FfiException.Failed("Bluetooth GATT error on $label (status=$status)")
    }
}
