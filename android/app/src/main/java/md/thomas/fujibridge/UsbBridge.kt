package md.thomas.fujibridge

import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import android.util.Log
import uniffi.fuji_ffi.AndroidUsbBridge
import uniffi.fuji_ffi.FfiException
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Direct Android USB-OTG PTP bulk transport implementing UniFFI [AndroidUsbBridge].
 * Bypasses Android MTP indexing delays and streams PTP containers straight to `fuji-core`.
 */
class UsbBridge(
    private val usbManager: UsbManager,
    private val device: UsbDevice,
) : AndroidUsbBridge {

    companion object {
        private const val TAG = "FujiUsb"
        const val FUJIFILM_VID = 0x04CB
        private const val PTP_TYPE_COMMAND = 1
        private const val PTP_TYPE_DATA = 2
        private const val PTP_TYPE_RESPONSE = 3
        private const val PTP_OP_OPEN_SESSION = 0x1002
        private const val PTP_OP_CLOSE_SESSION = 0x1003
        private const val IO_TIMEOUT_MS = 20_000
        private const val CLOSE_TIMEOUT_MS = 1_000
        private const val CHUNK_SIZE = 131_072

        fun findFujiDevice(usbManager: UsbManager): UsbDevice? =
            usbManager.deviceList.values.firstOrNull { it.vendorId == FUJIFILM_VID }

        fun displayName(dev: UsbDevice): String {
            val prod = try { dev.productName?.trim() } catch (_: Throwable) { null }
            if (!prod.isNullOrEmpty()) return prod
            return "Fujifilm USB (${String.format("%04X", dev.productId)})"
        }

        fun describeAttachedDevices(usbManager: UsbManager): List<String> =
            usbManager.deviceList.values.map { d ->
                val perm = if (usbManager.hasPermission(d)) "perm=yes" else "perm=no"
                val name = try { d.productName } catch (_: Throwable) { null } ?: "?"
                String.format(
                    "%04x:%04x %s ifaces=%d class=%d %s",
                    d.vendorId,
                    d.productId,
                    name,
                    d.interfaceCount,
                    d.deviceClass,
                    perm,
                )
            }
    }

    private val ioLock = Any()
    private val aborted = AtomicBoolean(false)

    @Volatile private var connection: UsbDeviceConnection? = null
    @Volatile private var usbInterface: UsbInterface? = null
    @Volatile private var epIn: UsbEndpoint? = null
    @Volatile private var epOut: UsbEndpoint? = null

    /** Immediately abort any in-flight USB transfer and release the interface. */
    fun abortNow() {
        aborted.set(true)
        val conn = connection
        val iface = usbInterface
        try {
            if (iface != null) conn?.releaseInterface(iface)
            conn?.close()
        } catch (_: Throwable) {
        } finally {
            connection = null
            usbInterface = null
            epIn = null
            epOut = null
        }
    }

    override fun openSession() = synchronized(ioLock) {
        aborted.set(false)
        closeSessionInternal(sendPtpClose = false)
        val conn = usbManager.openDevice(device)
            ?: throw FfiException.Failed("USB permission denied or camera disconnected")

        var chosenIface: UsbInterface? = null
        var chosenIn: UsbEndpoint? = null
        var chosenOut: UsbEndpoint? = null

        for (i in 0 until device.interfaceCount) {
            val iface = device.getInterface(i)
            var bulkIn: UsbEndpoint? = null
            var bulkOut: UsbEndpoint? = null
            for (e in 0 until iface.endpointCount) {
                val ep = iface.getEndpoint(e)
                if (ep.type == UsbConstants.USB_ENDPOINT_XFER_BULK) {
                    if (ep.direction == UsbConstants.USB_DIR_IN) bulkIn = ep
                    if (ep.direction == UsbConstants.USB_DIR_OUT) bulkOut = ep
                }
            }
            if (bulkIn != null && bulkOut != null) {
                chosenIface = iface
                chosenIn = bulkIn
                chosenOut = bulkOut
                if (iface.interfaceClass == UsbConstants.USB_CLASS_STILL_IMAGE) break
            }
        }

        val iface = chosenIface ?: run {
            conn.close()
            throw FfiException.Failed(
                "No PTP Still Image bulk interface (check camera USB Mode = USB CARD READER)",
            )
        }
        if (!conn.claimInterface(iface, true)) {
            conn.close()
            throw FfiException.Failed("Failed to claim USB PTP interface")
        }

        connection = conn
        usbInterface = iface
        epIn = chosenIn
        epOut = chosenOut

        Log.d(TAG, "Opened USB interface ${iface.id} class=${iface.interfaceClass} on ${displayName(device)}")

        // Send PTP OpenSession(sessionId = 1) matching LinuxUsbCamera::open_session.
        // Accepts OK (0x2001) or SessionAlreadyOpen (0x201E).
        val openCmd = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN).apply {
            putInt(16)
            putShort(PTP_TYPE_COMMAND.toShort())
            putShort(PTP_OP_OPEN_SESSION.toShort())
            putInt(0) // TransactionID 0
            putInt(1) // SessionID 1
        }.array()
        val packed = sendPtpLocked(openCmd, null)
        if (packed.size >= 12) {
            val dataLen = ByteBuffer.wrap(packed, 0, 4).order(ByteOrder.LITTLE_ENDIAN).int
            val respOff = 4 + dataLen
            if (respOff + 8 <= packed.size) {
                val rc = ((packed[respOff + 7].toInt() and 0xFF) shl 8) or
                    (packed[respOff + 6].toInt() and 0xFF)
                if (rc != 0x2001 && rc != 0x201E) {
                    closeSessionInternal(sendPtpClose = false)
                    throw FfiException.Failed("PTP OpenSession failed (0x${rc.toString(16)})")
                }
            }
        }
    }

    override fun sendPtp(command: ByteArray, outData: ByteArray?): ByteArray = synchronized(ioLock) {
        sendPtpLocked(command, outData)
    }

    private fun sendPtpLocked(command: ByteArray, outData: ByteArray?): ByteArray {
        if (aborted.get()) throw FfiException.Failed("Cancelled")
        val conn = connection ?: throw FfiException.Failed("USB session not open")
        val outEp = epOut ?: throw FfiException.Failed("Missing bulk OUT endpoint")
        val inEp = epIn ?: throw FfiException.Failed("Missing bulk IN endpoint")

        writeAll(conn, outEp, command)

        if (outData != null && outData.isNotEmpty()) {
            // Wrap raw outData in a PTP Data container sharing opcode + txid from command.
            val totalLen = 12 + outData.size
            val hdr = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN)
            hdr.putInt(totalLen)
            hdr.putShort(PTP_TYPE_DATA.toShort())
            hdr.put(command, 6, 6) // opcode (2) + transaction id (4)
            writeAll(conn, outEp, hdr.array() + outData)
        }

        var dataPayload = ByteArray(0)
        var responsePacket = ByteArray(0)

        while (true) {
            if (aborted.get()) throw FfiException.Failed("Cancelled")
            val container = readContainer(conn, inEp)
            if (container.size < 12) {
                throw FfiException.Failed("Short PTP USB container (${container.size} bytes)")
            }
            val type = ((container[5].toInt() and 0xFF) shl 8) or (container[4].toInt() and 0xFF)
            when (type) {
                PTP_TYPE_DATA -> {
                    dataPayload = container.copyOfRange(12, container.size)
                }
                PTP_TYPE_RESPONSE -> {
                    responsePacket = container
                    break
                }
                else -> {
                    // Ignore asynchronous PTP event container and continue reading response.
                }
            }
        }

        // Pack: u32_le(dataPayload.size) || dataPayload || responsePacket
        val out = ByteArrayOutputStream(4 + dataPayload.size + responsePacket.size)
        val lenBuf = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(dataPayload.size)
        out.write(lenBuf.array())
        out.write(dataPayload)
        out.write(responsePacket)
        return out.toByteArray()
    }

    override fun closeSession() {
        synchronized(ioLock) {
            closeSessionInternal(sendPtpClose = true)
        }
    }

    private fun closeSessionInternal(sendPtpClose: Boolean) {
        val conn = connection
        val iface = usbInterface
        val outEp = epOut
        val inEp = epIn
        if (sendPtpClose && conn != null && outEp != null && inEp != null) {
            try {
                val closeCmd = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN).apply {
                    putInt(12)
                    putShort(PTP_TYPE_COMMAND.toShort())
                    putShort(PTP_OP_CLOSE_SESSION.toShort())
                    putInt(0x00FF_FFFF)
                }.array()
                conn.bulkTransfer(outEp, closeCmd, closeCmd.size, CLOSE_TIMEOUT_MS)
                val resp = ByteArray(64)
                conn.bulkTransfer(inEp, resp, resp.size, CLOSE_TIMEOUT_MS)
            } catch (_: Throwable) {
            }
        }
        try {
            if (iface != null) conn?.releaseInterface(iface)
            conn?.close()
        } catch (_: Throwable) {
        } finally {
            connection = null
            usbInterface = null
            epIn = null
            epOut = null
        }
    }

    private fun writeAll(conn: UsbDeviceConnection, ep: UsbEndpoint, data: ByteArray) {
        var offset = 0
        while (offset < data.size) {
            if (aborted.get()) throw FfiException.Failed("Cancelled")
            val chunk = minOf(CHUNK_SIZE, data.size - offset)
            val slice = if (offset == 0 && chunk == data.size) data else data.copyOfRange(offset, offset + chunk)
            val sent = conn.bulkTransfer(ep, slice, slice.size, IO_TIMEOUT_MS)
            if (sent < 0) throw FfiException.Failed("USB bulk OUT error ($sent)")
            offset += sent
        }
    }

    private fun readContainer(conn: UsbDeviceConnection, ep: UsbEndpoint): ByteArray {
        val buf = ByteArray(CHUNK_SIZE)
        val first = conn.bulkTransfer(ep, buf, buf.size, IO_TIMEOUT_MS)
        if (first < 12) throw FfiException.Failed("USB bulk IN short header ($first)")

        val declared = ByteBuffer.wrap(buf, 0, 4).order(ByteOrder.LITTLE_ENDIAN).int
        val out = ByteArrayOutputStream(if (declared > 0 && declared < 16_777_216) declared else first)
        out.write(buf, 0, first)

        if (declared == -1) {
            var last = first
            while (last == buf.size) {
                if (aborted.get()) throw FfiException.Failed("Cancelled")
                last = conn.bulkTransfer(ep, buf, buf.size, IO_TIMEOUT_MS)
                if (last < 0) throw FfiException.Failed("USB bulk IN stream error ($last)")
                if (last > 0) out.write(buf, 0, last)
            }
        } else {
            while (out.size() < declared) {
                if (aborted.get()) throw FfiException.Failed("Cancelled")
                val n = conn.bulkTransfer(ep, buf, buf.size, IO_TIMEOUT_MS)
                if (n <= 0) throw FfiException.Failed("USB bulk IN EOF at ${out.size()}/$declared")
                out.write(buf, 0, n)
            }
        }
        val bytes = out.toByteArray()
        return if (declared in 12..bytes.size) bytes.copyOf(declared) else bytes
    }
}
