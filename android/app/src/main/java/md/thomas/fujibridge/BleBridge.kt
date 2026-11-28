package md.thomas.fujibridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothProfile
import android.content.Context
import android.os.Build
import uniffi.fuji_ffi.AndroidGattBridge
import uniffi.fuji_ffi.FfiException
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Serialized Android BLE GATT client implementing UniFFI [AndroidGattBridge].
 * Enforces one in-flight GATT operation at a time, negotiates MTU 517, distinguishes
 * CCCD indications vs notifications, and translates encryption errors into PAIRING_PENDING.
 */
@SuppressLint("MissingPermission")
class BleBridge(
    private val context: Context,
    private val device: BluetoothDevice,
) : AndroidGattBridge {

    companion object {
        private val CCCD_UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
        private const val OP_TIMEOUT_SEC = 10L
    }

    private val opLock = ReentrantLock()
    private val characteristics = ConcurrentHashMap<String, BluetoothGattCharacteristic>()
    private val valueQueues = ConcurrentHashMap<String, LinkedBlockingQueue<ByteArray>>()

    @Volatile private var gatt: BluetoothGatt? = null
    @Volatile private var connectLatch = CountDownLatch(1)
    @Volatile private var connectedOk = false

    @Volatile private var pendingLatch: CountDownLatch? = null
    @Volatile private var pendingStatus: Int = BluetoothGatt.GATT_FAILURE
    @Volatile private var pendingBytes: ByteArray = ByteArray(0)

    private val callback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            if (status == BluetoothGatt.GATT_SUCCESS && newState == BluetoothProfile.STATE_CONNECTED) {
                g.requestMtu(517)
            } else {
                connectedOk = false
                connectLatch.countDown()
                pendingStatus = BluetoothGatt.GATT_FAILURE
                pendingLatch?.countDown()
            }
        }

        override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
            g.discoverServices()
        }

        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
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
                val v = characteristic.value ?: ByteArray(0)
                valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }.offer(v)
            }
        }
    }

    fun connect(timeoutSeconds: Long = 15L): Boolean {
        close()
        connectLatch = CountDownLatch(1)
        connectedOk = false
        gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
        connectLatch.await(timeoutSeconds, TimeUnit.SECONDS)
        return connectedOk
    }

    fun close() {
        try {
            gatt?.disconnect()
            gatt?.close()
        } catch (_: Throwable) {
        } finally {
            gatt = null
            characteristics.clear()
        }
    }

    override fun hasCharacteristic(uuid: String): Boolean =
        characteristics.containsKey(uuid.lowercase(Locale.ROOT))

    override fun readCharacteristic(uuid: String): ByteArray = opLock.withLock {
        val g = gatt ?: throw FfiException.Failed("BLE not connected")
        val ch = characteristics[uuid.lowercase(Locale.ROOT)]
            ?: throw FfiException.Failed("Missing characteristic $uuid")
        val latch = CountDownLatch(1)
        pendingLatch = latch
        pendingStatus = BluetoothGatt.GATT_FAILURE
        pendingBytes = ByteArray(0)

        if (!g.readCharacteristic(ch)) {
            throw FfiException.Failed("readCharacteristic($uuid) rejected")
        }
        if (!latch.await(OP_TIMEOUT_SEC, TimeUnit.SECONDS)) {
            throw FfiException.Failed("readCharacteristic($uuid) timed out")
        }
        checkGattStatus(pendingStatus, "read $uuid")
        pendingBytes
    }

    override fun writeCharacteristic(uuid: String, value: ByteArray) = opLock.withLock {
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
        if (!ok) throw FfiException.Failed("writeCharacteristic($uuid) rejected")
        if (!latch.await(OP_TIMEOUT_SEC, TimeUnit.SECONDS)) {
            throw FfiException.Failed("writeCharacteristic($uuid) timed out")
        }
        checkGattStatus(pendingStatus, "write $uuid")
    }

    override fun subscribeCharacteristic(uuid: String, isIndication: Boolean) = opLock.withLock {
        val g = gatt ?: return
        val key = uuid.lowercase(Locale.ROOT)
        val ch = characteristics[key] ?: return
        valueQueues.computeIfAbsent(key) { LinkedBlockingQueue() }
        g.setCharacteristicNotification(ch, true)
        val cccd = ch.getDescriptor(CCCD_UUID) ?: return
        val payload = if (isIndication) {
            BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
        } else {
            BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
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
        throw FfiException.Failed("GATT error on $label: status=$status")
    }
}
