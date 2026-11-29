package md.thomas.fujibridge

import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.provider.MediaStore
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.security.MessageDigest
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Bidirectional Favorite/Like bridge between Fuji Bridge and Folio Photos:
 * - Immediate explicit broadcast to Folio Photos (`md.th0rgal.foliophotos.ACTION_FAVORITE_SYNCED`)
 * - Idempotent JPEG upload (`POST /v1/upload?source=fuji`) + CRDT op (`POST /v1/ops`) to Folio hub
 * - Offline queue in SharedPreferences when phone is on Fuji camera Wi-Fi AP, auto-flushed on resume/import
 * - Pulls remote `source=fuji&favorites_only=true` from Folio hub so Desktop/Android favorites reflect here
 */
object FolioSyncBridge {

    private const val TAG = "FolioSyncBridge"
    private const val PREFS_NAME = "folio_sync_bridge"
    private const val KEY_HUB_URL = "hub_url"
    private const val KEY_LIKED_STEMS = "liked_stems"
    private const val KEY_STEM_SHA_JSON = "stem_sha_json"
    private const val KEY_UPLOADED_SHAS = "uploaded_shas"
    private const val KEY_PENDING_LIKES_JSON = "pending_likes_json"

    const val DEFAULT_HUB_URL = "http://10.88.50.30:8742"
    const val FOLIO_PACKAGE = "md.th0rgal.foliophotos"
    const val ACTION_FAVORITE_SYNCED = "md.th0rgal.foliophotos.ACTION_FAVORITE_SYNCED"
    const val DEVICE_ID = "razr-fuji-bridge"

    const val STATUS_SYNCED = "synced"
    const val STATUS_PENDING = "pending"
    const val STATUS_ERROR = "error"

    private data class PendingLike(
        val stem: String,
        val sha256: String,
        val filename: String,
        val localPath: String,
        val favorite: Boolean,
        val wallMs: Long,
        val film: String,
        val needsUpload: Boolean,
    ) {
        fun toJson(): JSONObject = JSONObject().apply {
            put("stem", stem)
            put("sha256", sha256)
            put("filename", filename)
            put("local_path", localPath)
            put("favorite", favorite)
            put("wall_ms", wallMs)
            put("film", film)
            put("needs_upload", needsUpload)
        }

        companion object {
            fun fromJson(o: JSONObject): PendingLike? {
                val stem = o.optString("stem", "").trim().uppercase(Locale.US)
                if (stem.isEmpty()) return null
                return PendingLike(
                    stem = stem,
                    sha256 = o.optString("sha256", "").trim(),
                    filename = o.optString("filename", "$stem.JPG"),
                    localPath = o.optString("local_path", ""),
                    favorite = o.optBoolean("favorite", true),
                    wallMs = o.optLong("wall_ms", System.currentTimeMillis()),
                    film = o.optString("film", ""),
                    needsUpload = o.optBoolean("needs_upload", true),
                )
            }
        }
    }

    private val bridgeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val stateLock = Any()
    private val flushing = AtomicBoolean(false)

    @Volatile private var prefs: SharedPreferences? = null
    @Volatile private var hubUrl: String = DEFAULT_HUB_URL

    private val stemToSha = LinkedHashMap<String, String>()
    private val uploadedShas = LinkedHashSet<String>()
    private val pendingQueue = LinkedHashMap<String, PendingLike>()

    private val _likedStems = MutableStateFlow<Set<String>>(emptySet())
    val likedStems: StateFlow<Set<String>> = _likedStems.asStateFlow()

    private val _syncStatus = MutableStateFlow<Map<String, String>>(emptyMap())
    val syncStatus: StateFlow<Map<String, String>> = _syncStatus.asStateFlow()

    fun init(context: Context) {
        val app = context.applicationContext
        synchronized(stateLock) {
            if (prefs != null) return
            val sp = app.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            prefs = sp

            hubUrl = sp.getString(KEY_HUB_URL, DEFAULT_HUB_URL)
                ?.trim()
                ?.trimEnd('/')
                ?.takeIf { it.isNotEmpty() }
                ?: DEFAULT_HUB_URL

            val savedLiked = sp.getStringSet(KEY_LIKED_STEMS, emptySet())
                ?.map { it.trim().uppercase(Locale.US) }
                ?.filter { it.isNotEmpty() }
                ?.toSet()
                ?: emptySet()

            stemToSha.clear()
            runCatching {
                val obj = JSONObject(sp.getString(KEY_STEM_SHA_JSON, "{}") ?: "{}")
                val keys = obj.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    val v = obj.optString(k, "")
                    if (k.isNotBlank() && v.isNotBlank()) {
                        stemToSha[k.uppercase(Locale.US)] = v
                    }
                }
            }

            uploadedShas.clear()
            sp.getStringSet(KEY_UPLOADED_SHAS, emptySet())
                ?.filter { it.isNotBlank() }
                ?.let { uploadedShas.addAll(it) }

            pendingQueue.clear()
            val initialStatuses = LinkedHashMap<String, String>()
            runCatching {
                val arr = JSONArray(sp.getString(KEY_PENDING_LIKES_JSON, "[]") ?: "[]")
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val p = PendingLike.fromJson(o) ?: continue
                    pendingQueue[p.stem] = p
                    initialStatuses[p.stem] = STATUS_PENDING
                }
            }

            _likedStems.value = savedLiked
            _syncStatus.value = initialStatuses
        }
    }

    fun getHubUrl(): String = hubUrl

    fun setHubUrl(context: Context, url: String) {
        init(context)
        val clean = url.trim().trimEnd('/').ifEmpty { DEFAULT_HUB_URL }
        synchronized(stateLock) {
            hubUrl = clean
            prefs?.edit()?.putString(KEY_HUB_URL, clean)?.apply()
        }
    }

    fun sha256ForStem(stem: String): String? = synchronized(stateLock) {
        stemToSha[stem.trim().uppercase(Locale.US)]
    }

    fun isLiked(stem: String): Boolean =
        _likedStems.value.contains(stem.trim().uppercase(Locale.US))

    /**
     * Optimistically toggles like state, broadcasts immediately to Folio Photos,
     * and uploads + pushes CRDT `set_favorite` op to the Folio hub (queuing offline if unreachable).
     */
    fun toggleLike(context: Context, item: ImportedItemUi) {
        val app = context.applicationContext
        init(app)
        val stem = item.stem.trim().uppercase(Locale.US)
        if (stem.isEmpty()) return

        val nextLiked: Boolean
        synchronized(stateLock) {
            val cur = _likedStems.value.toMutableSet()
            nextLiked = if (cur.contains(stem)) {
                cur.remove(stem)
                false
            } else {
                cur.add(stem)
                true
            }
            _likedStems.value = cur.toSet()
            persistLikedLocked(cur)
        }
        setStatus(stem, STATUS_PENDING)

        bridgeScope.launch {
            val nowMs = System.currentTimeMillis()
            val file = resolvePhotoFile(app, item)
            val bytes = file?.takeIf { it.isFile && it.canRead() }?.let {
                runCatching { it.readBytes() }.getOrNull()
            }
            val sha256 = when {
                bytes != null && bytes.isNotEmpty() -> sha256Hex(bytes)
                else -> synchronized(stateLock) { stemToSha[stem] }.orEmpty()
            }
            val filename = file?.name ?: "${stem}.JPG"
            val localPath = file?.absolutePath ?: item.previewPath.orEmpty()

            if (sha256.isNotEmpty()) {
                synchronized(stateLock) {
                    stemToSha[stem] = sha256
                    persistStemShaLocked()
                }
            }

            // 1. Immediate explicit intent broadcast to Folio Photos on the same device
            val mediaUri = resolveMediaStoreUri(app, filename)
            sendFolioBroadcast(
                app = app,
                sha256 = sha256,
                stem = stem,
                filename = filename,
                localPath = localPath,
                mediaUri = mediaUri,
                favorite = nextLiked,
                film = item.film,
            )

            if (sha256.isEmpty()) {
                setStatus(stem, STATUS_ERROR)
                FujiTransferEngine.appendLog("Folio", "Cannot sync $stem: missing JPEG bytes")
                return@launch
            }

            val alreadyUploaded = synchronized(stateLock) { uploadedShas.contains(sha256) }
            val needsUpload = nextLiked && !alreadyUploaded

            val pending = PendingLike(
                stem = stem,
                sha256 = sha256,
                filename = filename,
                localPath = localPath,
                favorite = nextLiked,
                wallMs = nowMs,
                film = item.film,
                needsUpload = needsUpload,
            )

            val synced = trySyncSingle(pending, preloadedBytes = bytes)
            if (synced) {
                synchronized(stateLock) {
                    pendingQueue.remove(stem)
                    persistPendingLocked()
                }
                setStatus(stem, STATUS_SYNCED)
                FujiTransferEngine.appendLog(
                    "Folio",
                    "${if (nextLiked) "Starred" else "Unstarred"} $stem -> synced to Folio",
                )
            } else {
                synchronized(stateLock) {
                    pendingQueue[stem] = pending
                    persistPendingLocked()
                }
                setStatus(stem, STATUS_PENDING)
                FujiTransferEngine.appendLog(
                    "Folio",
                    "Queued $stem (${if (nextLiked) "★" else "unstar"}) for Folio hub",
                )
            }
        }
    }

    /**
     * Retries queued offline likes/uploads against the Folio hub and pulls remote
     * `source=fuji&favorites_only=true` assets so favorites made in Folio Desktop/Android
     * show up in Fuji Bridge.
     */
    fun flushPendingAndRefresh(context: Context) {
        val app = context.applicationContext
        init(app)
        if (!flushing.compareAndSet(false, true)) return

        bridgeScope.launch {
            try {
                // 1. Flush queued offline likes/uploads
                val snapshot: List<PendingLike> = synchronized(stateLock) {
                    pendingQueue.values.toList()
                }
                for (entry in snapshot) {
                    val file = entry.localPath.takeIf { it.isNotEmpty() }?.let { File(it) }
                    val bytes = if (entry.needsUpload && file != null && file.isFile && file.canRead()) {
                        runCatching { file.readBytes() }.getOrNull()
                    } else {
                        null
                    }
                    val ok = try {
                        trySyncSingle(entry, preloadedBytes = bytes, throwOnNetwork = true)
                    } catch (_: IOException) {
                        // Hub unreachable (e.g. phone on Fuji camera Wi-Fi AP) — stop early and keep queue intact
                        break
                    }
                    if (ok) {
                        synchronized(stateLock) {
                            if (pendingQueue[entry.stem]?.wallMs == entry.wallMs) {
                                pendingQueue.remove(entry.stem)
                                persistPendingLocked()
                            }
                        }
                        setStatus(entry.stem, STATUS_SYNCED)
                        FujiTransferEngine.appendLog("Folio", "Flushed queued ${entry.stem} to Folio")
                    }
                }

                // 2. Pull remote Fuji favorites from Folio hub
                val remoteFavs = fetchRemoteFujiFavorites()
                if (remoteFavs != null) {
                    synchronized(stateLock) {
                        val pendingStems = pendingQueue.keys.toSet()
                        val remoteStems = LinkedHashSet<String>()
                        for ((stem, sha) in remoteFavs) {
                            remoteStems.add(stem)
                            if (sha.isNotEmpty()) {
                                stemToSha[stem] = sha
                                uploadedShas.add(sha)
                            }
                        }

                        // Merge: start with remote favorites, preserve any locally pending decisions,
                        // and keep local liked stems whose sha was never seen on hub yet.
                        val merged = LinkedHashSet<String>()
                        merged.addAll(remoteStems)
                        for (localStem in _likedStems.value) {
                            if (localStem in pendingStems) {
                                if (pendingQueue[localStem]?.favorite == true) {
                                    merged.add(localStem)
                                }
                            } else {
                                val knownSha = stemToSha[localStem]
                                // If we already know it was synced to hub and is no longer favorited remotely, drop it
                                if (knownSha == null || knownSha !in uploadedShas) {
                                    merged.add(localStem)
                                }
                            }
                        }
                        // Ensure explicit pending un-likes override remote state until flushed
                        for ((pStem, pEntry) in pendingQueue) {
                            if (pEntry.favorite) merged.add(pStem) else merged.remove(pStem)
                        }

                        _likedStems.value = merged.toSet()
                        persistLikedLocked(merged)
                        persistStemShaLocked()
                        persistUploadedLocked()
                    }
                }
            } catch (t: Throwable) {
                Log.d(TAG, "flushPendingAndRefresh error: ${t.message}")
            } finally {
                flushing.set(false)
            }
        }
    }

    private fun trySyncSingle(
        entry: PendingLike,
        preloadedBytes: ByteArray? = null,
        throwOnNetwork: Boolean = false,
    ): Boolean {
        val base = hubUrl.trim().trimEnd('/')
        if (base.isEmpty()) return false

        val alreadyUploaded = synchronized(stateLock) { uploadedShas.contains(entry.sha256) }
        if (entry.favorite && !alreadyUploaded) {
            val bytes = preloadedBytes ?: entry.localPath
                .takeIf { it.isNotEmpty() }
                ?.let { File(it) }
                ?.takeIf { it.isFile && it.canRead() }
                ?.let { runCatching { it.readBytes() }.getOrNull() }

            if (bytes != null && bytes.isNotEmpty()) {
                val uploadedOk = uploadJpegToHub(base, entry.filename, bytes, throwOnNetwork)
                if (!uploadedOk) return false
                synchronized(stateLock) {
                    uploadedShas.add(entry.sha256)
                    persistUploadedLocked()
                }
            }
        }

        return postFavoriteOpToHub(
            base = base,
            sha256 = entry.sha256,
            favorite = entry.favorite,
            wallMs = entry.wallMs,
            throwOnNetwork = throwOnNetwork,
        )
    }

    private fun uploadJpegToHub(
        base: String,
        filename: String,
        bytes: ByteArray,
        throwOnNetwork: Boolean,
    ): Boolean {
        val qFile = URLEncoder.encode(filename, "UTF-8")
        val url = "$base/v1/upload?source=fuji&filename=$qFile"
        var conn: HttpURLConnection? = null
        return try {
            conn = (URL(url).openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 4500
                readTimeout = 30_000
                useCaches = false
                doOutput = true
                setRequestProperty("Content-Type", "application/octet-stream")
                setRequestProperty("Accept", "application/json")
                setFixedLengthStreamingMode(bytes.size)
            }
            conn.outputStream.use { it.write(bytes) }
            val code = conn.responseCode
            drainQuietly(conn, code)
            code in 200..299
        } catch (io: IOException) {
            if (throwOnNetwork) throw io
            false
        } catch (_: Throwable) {
            false
        } finally {
            conn?.disconnect()
        }
    }

    private fun postFavoriteOpToHub(
        base: String,
        sha256: String,
        favorite: Boolean,
        wallMs: Long,
        throwOnNetwork: Boolean,
    ): Boolean {
        val payload = JSONObject().apply {
            val hlc = JSONObject().apply {
                put("wall_ms", wallMs)
                put("counter", 0)
                put("device_id", DEVICE_ID)
            }
            val opObj = JSONObject().apply {
                put("hlc", hlc)
                put("asset", sha256)
                put("op", "set_favorite")
                put("value", favorite)
            }
            put("ops", JSONArray().put(opObj))
        }.toString().toByteArray(Charsets.UTF_8)

        var conn: HttpURLConnection? = null
        return try {
            conn = (URL("$base/v1/ops").openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 4500
                readTimeout = 10_000
                useCaches = false
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
                setRequestProperty("Accept", "application/json")
                setFixedLengthStreamingMode(payload.size)
            }
            conn.outputStream.use { it.write(payload) }
            val code = conn.responseCode
            drainQuietly(conn, code)
            code in 200..299
        } catch (io: IOException) {
            if (throwOnNetwork) throw io
            false
        } catch (_: Throwable) {
            false
        } finally {
            conn?.disconnect()
        }
    }

    private fun fetchRemoteFujiFavorites(): List<Pair<String, String>>? {
        val base = hubUrl.trim().trimEnd('/')
        if (base.isEmpty()) return null
        var conn: HttpURLConnection? = null
        return try {
            conn = (URL("$base/v1/assets?source=fuji&favorites_only=true&limit=2000").openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 4000
                readTimeout = 10_000
                useCaches = false
                setRequestProperty("Accept", "application/json")
            }
            if (conn.responseCode !in 200..299) return null
            val body = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            val root = JSONObject(body)
            val arr = root.optJSONArray("assets") ?: return emptyList()
            buildList(arr.length()) {
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val sha = o.optString("sha256", "").trim()
                    val filename = o.optString("filename", "").trim()
                    if (filename.isNotEmpty()) {
                        val stem = File(filename).nameWithoutExtension.trim().uppercase(Locale.US)
                        if (stem.isNotEmpty()) {
                            add(stem to sha)
                        }
                    }
                }
            }
        } catch (_: Throwable) {
            null
        } finally {
            conn?.disconnect()
        }
    }

    private fun sendFolioBroadcast(
        app: Context,
        sha256: String,
        stem: String,
        filename: String,
        localPath: String,
        mediaUri: String?,
        favorite: Boolean,
        film: String,
    ) {
        try {
            val intent = Intent(ACTION_FAVORITE_SYNCED).apply {
                setPackage(FOLIO_PACKAGE)
                putExtra("sha256", sha256)
                putExtra("stem", stem)
                putExtra("filename", filename)
                putExtra("local_path", localPath)
                if (!mediaUri.isNullOrEmpty()) {
                    putExtra("media_uri", mediaUri)
                }
                putExtra("favorite", favorite)
                putExtra("source", "fuji")
                putExtra("film", film)
            }
            app.sendBroadcast(intent)
        } catch (t: Throwable) {
            Log.d(TAG, "sendBroadcast failed: ${t.message}")
        }
    }

    private fun resolvePhotoFile(app: Context, item: ImportedItemUi): File? {
        item.previewPath?.takeIf { it.isNotBlank() }?.let { path ->
            val f = File(path)
            if (f.isFile) return f
        }
        val dir = File(app.filesDir, "FujiBridge")
        if (!dir.isDirectory) return null
        val stemUpper = item.stem.trim().uppercase(Locale.US)
        return dir.listFiles()?.firstOrNull { f ->
            f.isFile &&
                f.nameWithoutExtension.uppercase(Locale.US) == stemUpper &&
                (f.extension.equals("jpg", true) || f.extension.equals("jpeg", true))
        }
    }

    private fun resolveMediaStoreUri(app: Context, filename: String): String? {
        val collection = MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        return try {
            app.contentResolver.query(
                collection,
                arrayOf(MediaStore.MediaColumns._ID, MediaStore.MediaColumns.RELATIVE_PATH),
                "${MediaStore.MediaColumns.DISPLAY_NAME} = ?",
                arrayOf(filename),
                "${MediaStore.MediaColumns.DATE_ADDED} DESC",
            )?.use { cursor ->
                var fallbackId: Long? = null
                while (cursor.moveToNext()) {
                    val id = cursor.getLong(0)
                    val relPath = cursor.getString(1).orEmpty()
                    if (relPath.contains("Fuji Bridge", ignoreCase = true)) {
                        return ContentUris.withAppendedId(collection, id).toString()
                    }
                    if (fallbackId == null) fallbackId = id
                }
                fallbackId?.let { ContentUris.withAppendedId(collection, it).toString() }
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        val sb = StringBuilder(digest.size * 2)
        for (b in digest) {
            sb.append(String.format(Locale.US, "%02x", b))
        }
        return sb.toString()
    }

    private fun setStatus(stem: String, status: String) {
        _syncStatus.update { cur -> cur + (stem to status) }
    }

    private fun drainQuietly(conn: HttpURLConnection, code: Int) {
        runCatching {
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            stream?.use { it.readBytes() }
        }
    }

    private fun persistLikedLocked(set: Set<String>) {
        prefs?.edit()?.putStringSet(KEY_LIKED_STEMS, set.toSet())?.apply()
    }

    private fun persistStemShaLocked() {
        val obj = JSONObject()
        for ((k, v) in stemToSha) {
            obj.put(k, v)
        }
        prefs?.edit()?.putString(KEY_STEM_SHA_JSON, obj.toString())?.apply()
    }

    private fun persistUploadedLocked() {
        prefs?.edit()?.putStringSet(KEY_UPLOADED_SHAS, uploadedShas.toSet())?.apply()
    }

    private fun persistPendingLocked() {
        val arr = JSONArray()
        for (p in pendingQueue.values) {
            arr.put(p.toJson())
        }
        prefs?.edit()?.putString(KEY_PENDING_LIKES_JSON, arr.toString())?.apply()
    }
}
