package md.thomas.fujibridge

import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import uniffi.fuji_ffi.AndroidUsbBridge
import uniffi.fuji_ffi.FfiException
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Direct Android USB-OTG PTP bulk transport implementing UniFFI [AndroidUsbBridge].
 * Bypasses Android MTP indexing delays and streams 1 MB PTP containers straight to `fuji-core`.
 */
class UsbBridge(
    private val usbManager: UsbManager,
    private val device: UsbDevice,
) : AndroidUsbBridge {

    companion object {
        const val FUJIFILM_VID = 0x04CB
        private const val PTP_TYPE_DATA = 2
        private const val PTP_TYPE_RESPONSE = 3
        private const val IO_TIMEOUT_MS = 20_000
        private const val CHUNK_SIZE = 16_384

        fun findFujiDevice(usbManager: UsbManager): UsbDevice? =
            usbManager.deviceList.values.firstOrNull { it.vendorId == FUJIFILM_VID }
    }

    private var connection: UsbDeviceConnection? = null
    private var usbInterface: UsbInterface? = null
    private var epIn: UsbEndpoint? = null
    private var epOut: UsbEndpoint? = null

    @Synchronized
    override fun openSession() {
        closeSession()
        val conn = usbManager.openDevice(device)
            ?: throw FfiException.Failed("USB permission denied or device disconnected")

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
            throw FfiException.Failed("No PTP Still Image bulk interface on Fujifilm device")
        }
        if (!conn.claimInterface(iface, true)) {
            conn.close()
            throw FfiException.Failed("Failed to claim USB PTP interface")
        }

        connection = conn
        usbInterface = iface
        epIn = chosenIn
        epOut = chosenOut
    }

    @Synchronized
    override fun sendPtp(command: ByteArray, outData: ByteArray?): ByteArray {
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

    @Synchronized
    override fun closeSession() {
        try {
            usbInterface?.let { connection?.releaseInterface(it) }
            connection?.close()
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
            // Unbounded container: read until a short packet.
            var last = first
            while (last == buf.size) {
                last = conn.bulkTransfer(ep, buf, buf.size, IO_TIMEOUT_MS)
                if (last < 0) throw FfiException.Failed("USB bulk IN stream error ($last)")
                if (last > 0) out.write(buf, 0, last)
            }
        } else {
            while (out.size() < declared) {
                val n = conn.bulkTransfer(ep, buf, buf.size, IO_TIMEOUT_MS)
                if (n <= 0) throw FfiException.Failed("USB bulk IN EOF at ${out.size()}/$declared")
                out.write(buf, 0, n)
            }
        }
        return out.toByteArray()
    }
}
