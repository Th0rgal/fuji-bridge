package md.thomas.fujibridge

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.util.LruCache
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SettingsBackupRestore
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

enum class AndroidNavTab(val label: String, val icon: ImageVector) {
    PHOTOS("Photos", Icons.Rounded.PhotoLibrary),
    RECIPES("Recipes", Icons.Rounded.Tune),
    BACKUP("Backup", Icons.Rounded.SettingsBackupRestore),
    DIAGNOSTICS("Trace", Icons.Rounded.Terminal),
}

enum class ImportFormatChoice(val apiValue: String, val label: String) {
    JPG("jpg_only", "JPG"),
    JPG_AND_RAW("jpg_and_raw", "J+R"),
    RAW("raw_only", "RAW"),
}

enum class ImportSizeChoice(val apiValue: String, val label: String) {
    ORIGINAL("original", "Orig"),
    SMALL("small", "3MP"),
    EXTRA_SMALL("extra_small", "XS"),
}

data class ImportedItemUi(
    val stem: String,
    val hasJpeg: Boolean,
    val hasRaw: Boolean,
    val hasVideo: Boolean = false,
    val film: String,
    val recipeText: String = "",
    val previewPath: String? = null,
    val sizeLabel: String,
)

data class FujiUiState(
    val navTab: AndroidNavTab = AndroidNavTab.PHOTOS,
    val cameraName: String = "No camera",
    val transportLabel: String = "Idle",
    val usbReady: Boolean = false,
    val bleTag: String? = null,
    val bleBonded: Boolean = false,
    val bleKind: String? = null,
    val busy: Boolean = false,
    val phase: String = "Plug USB-C or turn on camera Bluetooth",
    val progressIndex: Int = 0,
    val progressCount: Int = 0,
    val progressFraction: Float = 0f,
    val speedMbps: Double = 0.0,
    val format: ImportFormatChoice = ImportFormatChoice.JPG_AND_RAW,
    val size: ImportSizeChoice = ImportSizeChoice.ORIGINAL,
    val latestScope: Int? = 25,
    val imported: List<ImportedItemUi> = emptyList(),
    val logs: List<String> = emptyList(),
    val backupSummary: String = "No camera backup yet",
)

private object ThumbCache {
    private val cache = object : LruCache<String, ImageBitmap>(48) {}

    suspend fun load(path: String, maxDimPx: Int): ImageBitmap? {
        val key = "$path@$maxDimPx"
        cache.get(key)?.let { return it }
        return withContext(Dispatchers.IO) {
            try {
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeFile(path, bounds)
                if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@withContext null
                var sample = 1
                val longest = maxOf(bounds.outWidth, bounds.outHeight)
                while (longest / (sample * 2) >= maxDimPx) {
                    sample *= 2
                }
                val opts = BitmapFactory.Options().apply {
                    inSampleSize = sample
                    inPreferredConfig = Bitmap.Config.RGB_565
                }
                val raw = BitmapFactory.decodeFile(path, opts) ?: return@withContext null
                val oriented = applyExifOrientation(path, raw)
                val img = oriented.asImageBitmap()
                cache.put(key, img)
                img
            } catch (_: Throwable) {
                null
            }
        }
    }

    private fun applyExifOrientation(path: String, bmp: Bitmap): Bitmap {
        val deg = try {
            when (ExifInterface(path).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
                ExifInterface.ORIENTATION_ROTATE_90 -> 90f
                ExifInterface.ORIENTATION_ROTATE_180 -> 180f
                ExifInterface.ORIENTATION_ROTATE_270 -> 270f
                else -> 0f
            }
        } catch (_: Throwable) {
            0f
        }
        if (deg == 0f) return bmp
        val m = Matrix().apply { postRotate(deg) }
        val rotated = Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true)
        if (rotated !== bmp) bmp.recycle()
        return rotated
    }
}

@Composable
fun FujiBridgeRoot(
    state: FujiUiState,
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onRefresh: () -> Unit,
    onBackupSettings: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
    onSelectSize: (ImportSizeChoice) -> Unit,
    onSelectScope: (Int?) -> Unit,
    onSelectTab: (AndroidNavTab) -> Unit,
) {
    val cfg = LocalConfiguration.current
    val isRazrCover = cfg.screenWidthDp <= 420 && cfg.screenHeightDp <= 420

    if (isRazrCover) {
        RazrCoverScreen(
            state = state,
            onPrimaryAction = if (state.usbReady) onImportUsb else onWakeAndImportWifi,
            onCancel = onCancel,
        )
    } else {
        FullPhoneScreen(
            state = state,
            onImportUsb = onImportUsb,
            onWakeAndImportWifi = onWakeAndImportWifi,
            onCancel = onCancel,
            onRefresh = onRefresh,
            onBackupSettings = onBackupSettings,
            onSelectFormat = onSelectFormat,
            onSelectSize = onSelectSize,
            onSelectScope = onSelectScope,
            onSelectTab = onSelectTab,
        )
    }
}

/**
 * Motorola Razr 60 Ultra 4.0" external cover-screen layout.
 * Keeps controls anchored in the top 72% so the bottom-right twin camera lenses never obscure UI.
 */
@Composable
private fun RazrCoverScreen(
    state: FujiUiState,
    onPrimaryAction: () -> Unit,
    onCancel: () -> Unit,
) {
    val pal = LocalFujiPalette.current
    val dotColor = when {
        state.usbReady || state.bleBonded -> pal.good
        state.bleTag != null -> pal.amber
        else -> pal.fgSubtle
    }
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(pal.bg)
            .padding(start = 14.dp, top = 14.dp, end = 14.dp, bottom = 84.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(dotColor)
                )
                Text(
                    text = state.cameraName,
                    style = MaterialTheme.typography.titleMedium,
                    color = pal.fgStrong,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.weight(1f))
                Text(
                    text = "${state.format.label}·${state.size.label}",
                    style = MaterialTheme.typography.labelSmall,
                    color = pal.accent,
                )
            }
            Text(
                text = state.phase,
                style = MaterialTheme.typography.bodyMedium,
                color = pal.fgMuted,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (state.busy) {
                if (state.progressCount > 0) {
                    LinearProgressIndicator(
                        progress = { state.progressFraction.coerceIn(0f, 1f) },
                        modifier = Modifier.fillMaxWidth().height(4.dp),
                        color = pal.accent,
                        trackColor = pal.border,
                    )
                    Text(
                        text = String.format(
                            "%d/%d · %.1f MB/s",
                            state.progressIndex,
                            state.progressCount,
                            state.speedMbps,
                        ),
                        style = MaterialTheme.typography.labelMedium,
                        color = pal.fgStrong,
                    )
                } else {
                    LinearProgressIndicator(
                        modifier = Modifier.fillMaxWidth().height(4.dp),
                        color = pal.accent,
                        trackColor = pal.border,
                    )
                }
            }
        }

        if (state.busy) {
            Button(
                onClick = onCancel,
                modifier = Modifier.fillMaxWidth().height(44.dp),
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = pal.bad,
                    contentColor = pal.bg,
                ),
            ) {
                Icon(Icons.Rounded.Stop, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text("Stop", style = MaterialTheme.typography.titleMedium)
            }
        } else {
            Button(
                onClick = onPrimaryAction,
                modifier = Modifier.fillMaxWidth().height(44.dp),
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = pal.fgStrong,
                    contentColor = pal.bg,
                ),
            ) {
                Text(
                    text = if (state.usbReady) "Import USB" else "Wake & Import",
                    style = MaterialTheme.typography.titleMedium,
                )
            }
        }
    }
}

@Composable
private fun FullPhoneScreen(
    state: FujiUiState,
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onRefresh: () -> Unit,
    onBackupSettings: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
    onSelectSize: (ImportSizeChoice) -> Unit,
    onSelectScope: (Int?) -> Unit,
    onSelectTab: (AndroidNavTab) -> Unit,
) {
    val pal = LocalFujiPalette.current
    var viewerItem by remember { mutableStateOf<ImportedItemUi?>(null) }

    Scaffold(
        containerColor = pal.bg,
        bottomBar = {
            NavigationBar(
                containerColor = pal.surface,
                tonalElevation = 0.dp,
            ) {
                AndroidNavTab.entries.forEach { tab ->
                    NavigationBarItem(
                        selected = state.navTab == tab,
                        onClick = { onSelectTab(tab) },
                        icon = {
                            Icon(
                                imageVector = tab.icon,
                                contentDescription = tab.label,
                                modifier = Modifier.size(20.dp),
                            )
                        },
                        label = {
                            Text(
                                text = tab.label,
                                style = MaterialTheme.typography.labelSmall,
                            )
                        },
                        colors = NavigationBarItemDefaults.colors(
                            selectedIconColor = pal.fgStrong,
                            selectedTextColor = pal.fgStrong,
                            unselectedIconColor = pal.fgMuted,
                            unselectedTextColor = pal.fgMuted,
                            indicatorColor = pal.surfaceElevated,
                        ),
                    )
                }
            }
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .padding(innerPadding)
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Fuji Bridge",
                    style = MaterialTheme.typography.headlineSmall,
                    color = pal.fgStrong,
                )
                Spacer(Modifier.weight(1f))
                IconButton(onClick = onRefresh, enabled = !state.busy) {
                    Icon(
                        imageVector = Icons.Rounded.Refresh,
                        contentDescription = "Scan USB and Bluetooth",
                        tint = pal.fgMuted,
                    )
                }
            }

            CameraCard(
                state = state,
                onImportUsb = onImportUsb,
                onWakeAndImportWifi = onWakeAndImportWifi,
                onCancel = onCancel,
                onSelectFormat = onSelectFormat,
                onSelectSize = onSelectSize,
                onSelectScope = onSelectScope,
            )

            when (state.navTab) {
                AndroidNavTab.PHOTOS -> ImportedPhotoGrid(
                    items = state.imported,
                    onOpen = { viewerItem = it },
                )
                AndroidNavTab.RECIPES -> RecipesList(state.imported)
                AndroidNavTab.BACKUP -> BackupPanel(state.backupSummary, state.busy, onBackupSettings)
                AndroidNavTab.DIAGNOSTICS -> DiagnosticsLogList(state.logs)
            }
        }
    }

    viewerItem?.let { item ->
        PhotoViewerDialog(item = item, onDismiss = { viewerItem = null })
    }
}

@Composable
private fun CameraCard(
    state: FujiUiState,
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
    onSelectSize: (ImportSizeChoice) -> Unit,
    onSelectScope: (Int?) -> Unit,
) {
    val pal = LocalFujiPalette.current
    val dotColor = when {
        state.usbReady || state.bleBonded -> pal.good
        state.bleTag != null -> pal.amber
        else -> pal.fgSubtle
    }
    val phaseIsError = state.phase.startsWith("Failed:") || state.phase.startsWith("USB failed:")

    Surface(
        color = pal.surface,
        shape = RoundedCornerShape(10.dp),
        border = BorderStroke(1.dp, pal.border),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    modifier = Modifier
                        .size(9.dp)
                        .clip(CircleShape)
                        .background(dotColor)
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    text = state.cameraName,
                    style = MaterialTheme.typography.headlineSmall,
                    color = pal.fgStrong,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    text = state.transportLabel,
                    style = MaterialTheme.typography.labelMedium,
                    color = if (state.usbReady) pal.good else if (state.bleTag != null && !state.bleBonded) pal.amber else pal.fgMuted,
                )
            }

            Text(
                text = state.phase,
                style = MaterialTheme.typography.bodyMedium,
                color = if (phaseIsError) pal.bad else pal.fgMuted,
            )

            if (state.busy) {
                if (state.progressCount > 0) {
                    LinearProgressIndicator(
                        progress = { state.progressFraction.coerceIn(0f, 1f) },
                        modifier = Modifier.fillMaxWidth().height(4.dp),
                        color = pal.accent,
                        trackColor = pal.border,
                    )
                    Text(
                        text = String.format(
                            "%d / %d · %.1f MB/s",
                            state.progressIndex,
                            state.progressCount,
                            state.speedMbps,
                        ),
                        style = MaterialTheme.typography.labelMedium,
                        color = pal.fgStrong,
                    )
                } else {
                    LinearProgressIndicator(
                        modifier = Modifier.fillMaxWidth().height(4.dp),
                        color = pal.accent,
                        trackColor = pal.border,
                    )
                }
            }

            // Row 1: Format (JPG / J+R / RAW) + Size (Orig / 3MP / XS)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                ImportFormatChoice.entries.forEach { choice ->
                    val selected = state.format == choice
                    ChipBox(
                        label = choice.label,
                        selected = selected,
                        accentBorder = true,
                        enabled = !state.busy,
                        onClick = { onSelectFormat(choice) },
                    )
                }
                Spacer(Modifier.weight(1f))
                ImportSizeChoice.entries.forEach { choice ->
                    val selected = state.size == choice
                    ChipBox(
                        label = choice.label,
                        selected = selected,
                        accentBorder = true,
                        enabled = !state.busy,
                        onClick = { onSelectSize(choice) },
                    )
                }
            }

            // Row 2: Scope count (Latest 5 / 25 / 100 / All)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = "Latest",
                    style = MaterialTheme.typography.labelSmall,
                    color = pal.fgSubtle,
                )
                Spacer(Modifier.width(2.dp))
                listOf(5 to "5", 25 to "25", 100 to "100", null to "All").forEach { (scope, label) ->
                    val selected = state.latestScope == scope
                    ChipBox(
                        label = label,
                        selected = selected,
                        accentBorder = false,
                        enabled = !state.busy,
                        onClick = { onSelectScope(scope) },
                    )
                }
                Spacer(Modifier.weight(1f))
                if (state.size != ImportSizeChoice.ORIGINAL) {
                    Text(
                        text = "Wi-Fi resize",
                        style = MaterialTheme.typography.labelSmall,
                        color = pal.accent,
                    )
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (state.busy) {
                    Button(
                        onClick = onCancel,
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.bad,
                            contentColor = pal.bg,
                        ),
                    ) {
                        Icon(Icons.Rounded.Stop, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Stop Import")
                    }
                } else {
                    Button(
                        onClick = if (state.usbReady) onImportUsb else onWakeAndImportWifi,
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(8.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = pal.fgStrong,
                            contentColor = pal.bg,
                        ),
                    ) {
                        Text(if (state.usbReady) "Import USB" else "Wake & Import Wi-Fi")
                    }
                    if (state.usbReady) {
                        OutlinedButton(
                            onClick = onWakeAndImportWifi,
                            shape = RoundedCornerShape(8.dp),
                            border = BorderStroke(1.dp, pal.border),
                        ) {
                            Text("Wi-Fi", color = pal.fg)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChipBox(
    label: String,
    selected: Boolean,
    accentBorder: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val pal = LocalFujiPalette.current
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(6.dp))
            .background(if (selected) pal.surfaceElevated else pal.bg)
            .border(
                1.dp,
                if (selected) (if (accentBorder) pal.accent else pal.fgMuted) else pal.border,
                RoundedCornerShape(6.dp),
            )
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 9.dp, vertical = 5.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = if (selected) pal.fgStrong else pal.fgMuted,
        )
    }
}

@Composable
private fun ImportedPhotoGrid(
    items: List<ImportedItemUi>,
    onOpen: (ImportedItemUi) -> Unit,
) {
    val pal = LocalFujiPalette.current
    if (items.isEmpty()) {
        Text(
            text = "No imported frames yet. Files are saved to Pictures/Fuji Bridge.\nFor USB-C: set camera USB Mode to USB Card Reader.",
            style = MaterialTheme.typography.bodyMedium,
            color = pal.fgSubtle,
        )
        return
    }
    LazyVerticalGrid(
        columns = GridCells.Fixed(2),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        contentPadding = PaddingValues(bottom = 12.dp),
    ) {
        items(items, key = { it.stem }) { item ->
            PhotoGridTile(item = item, onClick = { onOpen(item) })
        }
    }
}

@Composable
private fun PhotoGridTile(
    item: ImportedItemUi,
    onClick: () -> Unit,
) {
    val pal = LocalFujiPalette.current
    var thumb by remember(item.previewPath) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(item.previewPath) {
        thumb = item.previewPath?.let { ThumbCache.load(it, maxDimPx = 480) }
    }

    val badge = when {
        item.hasVideo -> "MOV"
        item.hasJpeg && item.hasRaw -> "J+R"
        item.hasRaw -> "RAW"
        else -> "JPG"
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(pal.surface)
            .border(1.dp, pal.border, RoundedCornerShape(8.dp))
            .clickable(onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(3f / 2f)
                .background(pal.surfaceElevated),
            contentAlignment = Alignment.Center,
        ) {
            val bmp = thumb
            if (bmp != null) {
                Image(
                    bitmap = bmp,
                    contentDescription = item.stem,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            } else if (item.hasVideo) {
                Icon(
                    imageVector = Icons.Rounded.Movie,
                    contentDescription = "Video",
                    tint = pal.fgMuted,
                    modifier = Modifier.size(32.dp),
                )
            } else {
                Text(
                    text = badge,
                    style = MaterialTheme.typography.labelMedium,
                    color = pal.fgSubtle,
                )
            }

            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .clip(RoundedCornerShape(4.dp))
                    .background(Color.Black.copy(alpha = 0.65f))
                    .padding(horizontal = 5.dp, vertical = 2.dp),
            ) {
                Text(
                    text = badge,
                    style = MaterialTheme.typography.labelSmall,
                    color = if (item.hasRaw) pal.accent else Color.White,
                )
            }
        }

        Column(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = item.stem,
                    style = MaterialTheme.typography.labelMedium,
                    color = pal.fgStrong,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = item.sizeLabel,
                    style = MaterialTheme.typography.labelSmall,
                    color = pal.fgSubtle,
                )
            }
            if (item.film.isNotEmpty()) {
                Text(
                    text = item.film,
                    style = MaterialTheme.typography.labelSmall,
                    color = pal.fgMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun PhotoViewerDialog(
    item: ImportedItemUi,
    onDismiss: () -> Unit,
) {
    val pal = LocalFujiPalette.current
    var fullBmp by remember(item.previewPath) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(item.previewPath) {
        fullBmp = item.previewPath?.let { ThumbCache.load(it, maxDimPx = 1600) }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(pal.bg)
                .statusBarsPadding()
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(item.stem, style = MaterialTheme.typography.headlineSmall, color = pal.fgStrong)
                    Text(
                        text = listOfNotNull(
                            item.film.takeIf { it.isNotEmpty() },
                            item.sizeLabel,
                        ).joinToString(" · "),
                        style = MaterialTheme.typography.labelMedium,
                        color = pal.fgMuted,
                    )
                }
                IconButton(onClick = onDismiss) {
                    Icon(Icons.Rounded.Close, contentDescription = "Close", tint = pal.fgStrong)
                }
            }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.Black),
                contentAlignment = Alignment.Center,
            ) {
                val bmp = fullBmp
                if (bmp != null) {
                    Image(
                        bitmap = bmp,
                        contentDescription = item.stem,
                        contentScale = ContentScale.Fit,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    Text(
                        text = if (item.hasVideo) "Video saved to Movies/Fuji Bridge" else "Loading preview...",
                        style = MaterialTheme.typography.bodyMedium,
                        color = pal.fgMuted,
                    )
                }
            }

            if (item.recipeText.isNotEmpty()) {
                Surface(
                    color = pal.surface,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.dp, pal.border),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier
                            .padding(12.dp)
                            .verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = "Fujifilm Recipe (MakerNote 0x927C)",
                            style = MaterialTheme.typography.labelMedium,
                            color = pal.accent,
                        )
                        Text(
                            text = item.recipeText,
                            style = MaterialTheme.typography.bodyMedium,
                            color = pal.fg,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun RecipesList(items: List<ImportedItemUi>) {
    val pal = LocalFujiPalette.current
    val grouped = items.filter { it.film.isNotEmpty() }.groupBy { it.film }
    if (grouped.isEmpty()) {
        Text(
            text = "MakerNote 0x927C recipes appear here after importing JPEGs or RAFs.",
            style = MaterialTheme.typography.bodyMedium,
            color = pal.fgSubtle,
        )
        return
    }
    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items(grouped.entries.toList()) { (film, photos) ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(pal.surface)
                    .border(1.dp, pal.border, RoundedCornerShape(8.dp))
                    .padding(12.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(film, style = MaterialTheme.typography.titleMedium, color = pal.fgStrong)
                Text("${photos.size} frames", style = MaterialTheme.typography.labelMedium, color = pal.fgMuted)
            }
        }
    }
}

@Composable
private fun BackupPanel(summary: String, busy: Boolean, onBackup: () -> Unit) {
    val pal = LocalFujiPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = "Camera settings backup (BLE ~33 KB .dat)",
            style = MaterialTheme.typography.titleMedium,
            color = pal.fgStrong,
        )
        Text(summary, style = MaterialTheme.typography.bodyMedium, color = pal.fgMuted)
        Button(
            onClick = onBackup,
            enabled = !busy,
            shape = RoundedCornerShape(8.dp),
            colors = ButtonDefaults.buttonColors(containerColor = pal.fgStrong, contentColor = pal.bg),
        ) {
            Text("Download camera settings over BLE")
        }
    }
}

@Composable
private fun DiagnosticsLogList(logs: List<String>) {
    val pal = LocalFujiPalette.current
    if (logs.isEmpty()) {
        Text(
            text = "Live USB-C, BLE, and PTP trace events appear here.",
            style = MaterialTheme.typography.bodyMedium,
            color = pal.fgSubtle,
        )
        return
    }
    LazyColumn(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        items(logs) { line ->
            Text(
                text = line,
                style = MaterialTheme.typography.labelSmall,
                color = pal.fgMuted,
            )
        }
    }
}
