package md.thomas.fujibridge

import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.os.Build
import android.provider.MediaStore
import android.util.LruCache
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SettingsBackupRestore
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.chrisbanes.haze.HazeState
import dev.chrisbanes.haze.HazeStyle
import dev.chrisbanes.haze.HazeTint
import dev.chrisbanes.haze.hazeEffect
import dev.chrisbanes.haze.hazeSource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Locale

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
    val latestScope: Int? = null,
    val imported: List<ImportedItemUi> = emptyList(),
    val logs: List<String> = emptyList(),
    val backupSummary: String = "No camera backup yet",
)

private object ThumbCache {
    private val cache = object : LruCache<String, ImageBitmap>(160) {}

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
                    inPreferredConfig = if (maxDimPx >= 1200) Bitmap.Config.ARGB_8888 else Bitmap.Config.RGB_565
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

private fun shareImportedItem(context: Context, item: ImportedItemUi) {
    val fileName = item.previewPath?.let { File(it).name } ?: "${item.stem}.JPG"
    val collection = if (item.hasVideo) {
        MediaStore.Video.Media.EXTERNAL_CONTENT_URI
    } else {
        MediaStore.Images.Media.EXTERNAL_CONTENT_URI
    }
    val mime = if (item.hasVideo) "video/*" else "image/jpeg"
    val uri = try {
        context.contentResolver.query(
            collection,
            arrayOf(MediaStore.MediaColumns._ID),
            "${MediaStore.MediaColumns.DISPLAY_NAME} = ?",
            arrayOf(fileName),
            "${MediaStore.MediaColumns.DATE_ADDED} DESC",
        )?.use { c ->
            if (c.moveToFirst()) {
                ContentUris.withAppendedId(collection, c.getLong(0))
            } else {
                null
            }
        }
    } catch (_: Throwable) {
        null
    } ?: return

    val send = Intent(Intent.ACTION_SEND).apply {
        type = mime
        putExtra(Intent.EXTRA_STREAM, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, item.stem))
}

@Composable
fun FujiBridgeRoot(
    state: FujiUiState,
    likedStems: Set<String> = emptySet(),
    syncStatus: Map<String, String> = emptyMap(),
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onRefresh: () -> Unit,
    onBackupSettings: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
    onSelectSize: (ImportSizeChoice) -> Unit,
    onSelectScope: (Int?) -> Unit,
    onSelectTab: (AndroidNavTab) -> Unit,
    onToggleLike: (ImportedItemUi) -> Unit = {},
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
            likedStems = likedStems,
            syncStatus = syncStatus,
            onImportUsb = onImportUsb,
            onWakeAndImportWifi = onWakeAndImportWifi,
            onCancel = onCancel,
            onRefresh = onRefresh,
            onBackupSettings = onBackupSettings,
            onSelectFormat = onSelectFormat,
            onSelectSize = onSelectSize,
            onSelectScope = onSelectScope,
            onSelectTab = onSelectTab,
            onToggleLike = onToggleLike,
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
    likedStems: Set<String>,
    syncStatus: Map<String, String>,
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onRefresh: () -> Unit,
    onBackupSettings: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
    onSelectSize: (ImportSizeChoice) -> Unit,
    onSelectScope: (Int?) -> Unit,
    onSelectTab: (AndroidNavTab) -> Unit,
    onToggleLike: (ImportedItemUi) -> Unit,
) {
    val pal = LocalFujiPalette.current
    val isDark = isSystemInDarkTheme()
    val navHazeState = remember { HazeState() }
    var viewerStartIndex by remember { mutableStateOf<Int?>(null) }
    var lastViewerIndex by remember { mutableStateOf(0) }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(pal.bg),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .hazeSource(state = navHazeState)
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp, vertical = 10.dp)
                .padding(bottom = 78.dp),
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
                    likedStems = likedStems,
                    onOpenIndex = { idx ->
                        lastViewerIndex = idx
                        viewerStartIndex = idx
                    },
                )
                AndroidNavTab.RECIPES -> RecipesList(state.imported)
                AndroidNavTab.BACKUP -> BackupPanel(state.backupSummary, state.busy, onBackupSettings)
                AndroidNavTab.DIAGNOSTICS -> DiagnosticsLogList(state.logs)
            }
        }

        // Folio-style floating frosted-glass bottom pill island
        FujiBottomPillBar(
            activeTab = state.navTab,
            photoCount = state.imported.size,
            isDark = isDark,
            hazeState = navHazeState,
            onSelectTab = onSelectTab,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(bottom = 14.dp),
        )

        AnimatedVisibility(
            visible = viewerStartIndex != null && state.imported.isNotEmpty(),
            enter = fadeIn(tween(180)) + scaleIn(initialScale = 0.96f, animationSpec = tween(220)),
            exit = fadeOut(tween(160)) + scaleOut(targetScale = 0.96f, animationSpec = tween(180)),
            modifier = Modifier.fillMaxSize(),
        ) {
            val startIdx = (viewerStartIndex ?: lastViewerIndex).coerceIn(0, (state.imported.lastIndex).coerceAtLeast(0))
            if (state.imported.isNotEmpty()) {
                FrostedPhotoPagerOverlay(
                    items = state.imported,
                    initialIndex = startIdx,
                    likedStems = likedStems,
                    syncStatus = syncStatus,
                    onToggleLike = onToggleLike,
                    onDismiss = { viewerStartIndex = null },
                )
            }
        }
    }
}

@Composable
private fun FujiBottomPillBar(
    activeTab: AndroidNavTab,
    photoCount: Int,
    isDark: Boolean,
    hazeState: HazeState,
    onSelectTab: (AndroidNavTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val pal = LocalFujiPalette.current
    val shape = RoundedCornerShape(999.dp)
    val glassBg = if (isDark) Color(0xFF161413) else Color(0xFFFBFAF6)
    val glassTint = if (isDark) glassBg.copy(alpha = 0.52f) else glassBg.copy(alpha = 0.70f)
    val borderColor = if (isDark) {
        Color(0xFFEAE5DC).copy(alpha = 0.20f)
    } else {
        Color(0xFF171614).copy(alpha = 0.12f)
    }
    val selectedBg = if (isDark) {
        Color(0xFFEAE5DC).copy(alpha = 0.14f)
    } else {
        Color(0xFF171614).copy(alpha = 0.08f)
    }
    val selectedBorder = if (isDark) {
        Color(0xFFEAE5DC).copy(alpha = 0.18f)
    } else {
        Color(0xFF171614).copy(alpha = 0.10f)
    }
    val style = remember(isDark) {
        HazeStyle(
            backgroundColor = glassBg,
            tint = HazeTint(glassTint),
            blurRadius = 22.dp,
            noiseFactor = if (isDark) 0.03f else 0.02f,
        )
    }

    Box(
        modifier = modifier
            .clip(shape)
            .hazeEffect(state = hazeState, style = style)
            .border(0.75.dp, borderColor, shape),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 5.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AndroidNavTab.entries.forEach { tab ->
                val selected = activeTab == tab
                val fg = when {
                    selected -> pal.fgStrong
                    isDark -> Color(0xFFD2CBC0).copy(alpha = 0.72f)
                    else -> pal.fgMuted
                }
                Row(
                    modifier = Modifier
                        .clip(shape)
                        .then(
                            if (selected) {
                                Modifier
                                    .background(selectedBg)
                                    .border(0.5.dp, selectedBorder, shape)
                            } else {
                                Modifier
                            },
                        )
                        .orbPressClickable { onSelectTab(tab) }
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Icon(
                        imageVector = tab.icon,
                        contentDescription = tab.label,
                        tint = fg,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = tab.label,
                        fontFamily = FujiBodySans,
                        fontSize = 12.sp,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        color = fg,
                        maxLines = 1,
                    )
                    if (tab == AndroidNavTab.PHOTOS && photoCount > 0) {
                        Text(
                            text = photoCount.toString(),
                            fontFamily = FujiMono,
                            fontSize = 9.5.sp,
                            fontWeight = FontWeight.Medium,
                            color = fg.copy(alpha = 0.72f),
                        )
                    }
                }
            }
        }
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

            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                ImportFormatChoice.entries.forEach { choice ->
                    ChipBox(
                        label = choice.label,
                        selected = state.format == choice,
                        accentBorder = true,
                        enabled = !state.busy,
                        onClick = { onSelectFormat(choice) },
                    )
                }
                Spacer(Modifier.weight(1f))
                ImportSizeChoice.entries.forEach { choice ->
                    ChipBox(
                        label = choice.label,
                        selected = state.size == choice,
                        accentBorder = true,
                        enabled = !state.busy,
                        onClick = { onSelectSize(choice) },
                    )
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = "Latest",
                    style = MaterialTheme.typography.labelSmall,
                    color = pal.fgSubtle,
                )
                Spacer(Modifier.width(2.dp))
                listOf(5 to "5", 25 to "25", 100 to "100", null to "All").forEach { (scope, label) ->
                    ChipBox(
                        label = label,
                        selected = state.latestScope == scope,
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
            .orbPressClickable(enabled = enabled, onClick = onClick)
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
    likedStems: Set<String>,
    onOpenIndex: (Int) -> Unit,
) {
    val pal = LocalFujiPalette.current
    val haptics = LocalHapticFeedback.current
    var gridColumns by remember { mutableIntStateOf(3) }
    if (items.isEmpty()) {
        Text(
            text = "No imported frames yet. Files are saved to Pictures/Fuji Bridge.\nFor USB-C: set camera USB Mode to USB Card Reader.",
            style = MaterialTheme.typography.bodyMedium,
            color = pal.fgSubtle,
        )
        return
    }
    val spacing = if (gridColumns >= 4) 3.dp else 4.dp
    Box(
        modifier = Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    var accumZoom = 1f
                    var pinching = false
                    do {
                        val event = awaitPointerEvent(PointerEventPass.Initial)
                        val pressedCount = event.changes.count { it.pressed }
                        if (pressedCount >= 2) {
                            pinching = true
                            val z = event.calculateZoom()
                            if (z.isFinite() && z > 0f) {
                                accumZoom *= z
                                if (accumZoom >= 1.24f) {
                                    val next = (gridColumns - 1).coerceAtLeast(2)
                                    if (next != gridColumns) {
                                        gridColumns = next
                                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    }
                                    accumZoom = 1f
                                } else if (accumZoom <= 0.80f) {
                                    val next = (gridColumns + 1).coerceAtMost(5)
                                    if (next != gridColumns) {
                                        gridColumns = next
                                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    }
                                    accumZoom = 1f
                                }
                            }
                            event.changes.forEach { it.consume() }
                        } else if (pinching) {
                            event.changes.forEach { it.consume() }
                        }
                    } while (event.changes.any { it.pressed })
                }
            },
    ) {
        LazyVerticalGrid(
            columns = GridCells.Fixed(gridColumns),
            verticalArrangement = Arrangement.spacedBy(spacing),
            horizontalArrangement = Arrangement.spacedBy(spacing),
            contentPadding = PaddingValues(bottom = 12.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            itemsIndexed(items, key = { _, it -> it.stem }) { index, item ->
                PhotoGridTile(
                    item = item,
                    isLiked = likedStems.contains(item.stem.uppercase(Locale.US)),
                    onClick = { onOpenIndex(index) },
                )
            }
        }
    }
}

@Composable
private fun PhotoGridTile(
    item: ImportedItemUi,
    isLiked: Boolean,
    onClick: () -> Unit,
) {
    val pal = LocalFujiPalette.current
    var thumb by remember(item.previewPath) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(item.previewPath) {
        thumb = item.previewPath?.let { ThumbCache.load(it, maxDimPx = 540) }
    }

    val badge = when {
        item.hasVideo -> "MOV"
        item.hasJpeg && item.hasRaw -> "J+R"
        item.hasRaw -> "RAW"
        else -> "JPG"
    }

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .aspectRatio(4f / 3f)
            .clip(RoundedCornerShape(12.dp))
            .background(pal.surfaceElevated)
            .border(1.dp, Color(0xFFEAE5DC).copy(alpha = 0.14f), RoundedCornerShape(12.dp))
            .orbPressClickable(onClick = onClick),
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
                modifier = Modifier.align(Alignment.Center).size(32.dp),
            )
        } else {
            Text(
                text = badge,
                style = MaterialTheme.typography.labelMedium,
                color = pal.fgSubtle,
                modifier = Modifier.align(Alignment.Center),
            )
        }

        // Subtle bottom editorial gradient overlay
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .height(54.dp)
                .background(
                    Brush.verticalGradient(
                        colors = listOf(Color.Transparent, Color(0xCC0D0C0B)),
                    ),
                ),
        )

        if (isLiked) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(7.dp)
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(Color(0xFF141414).copy(alpha = 0.52f))
                    .border(0.5.dp, Color(0xFFEAE5DC).copy(alpha = 0.24f), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Favorite,
                    contentDescription = "Favorite in Folio",
                    tint = Color(0xFFEF7F8B),
                    modifier = Modifier.size(12.dp),
                )
            }
        }

        Box(
            modifier = Modifier
                .align(Alignment.TopEnd)
                .padding(7.dp)
                .clip(RoundedCornerShape(999.dp))
                .background(Color(0x99131110))
                .border(0.75.dp, Color(0xFFEAE5DC).copy(alpha = 0.22f), RoundedCornerShape(999.dp))
                .padding(horizontal = 6.dp, vertical = 2.dp),
        ) {
            Text(
                text = badge,
                style = MaterialTheme.typography.labelSmall,
                color = if (item.hasRaw) pal.accent else Color(0xFFF4F4F5),
            )
        }

        Column(
            modifier = Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .padding(horizontal = 9.dp, vertical = 7.dp),
            verticalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            Text(
                text = item.stem,
                style = MaterialTheme.typography.labelMedium,
                color = Color(0xFFF4F4F5),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (item.film.isNotEmpty()) {
                Text(
                    text = item.film,
                    style = MaterialTheme.typography.labelSmall,
                    color = Color(0xFFD2CBC0),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/**
 * Full-bleed Monolith-inspired frosted-glass swipeable photo viewer:
 * - Ambient blurred photo backdrop (no harsh black letterbox bars)
 * - Smooth HorizontalPager across all imported frames (plus double-tap zoom)
 * - Real-time Haze frosted-glass floating pills for header, close, recipe card, and share
 * - Tap photo to toggle distraction-free view
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FrostedPhotoPagerOverlay(
    items: List<ImportedItemUi>,
    initialIndex: Int,
    likedStems: Set<String>,
    syncStatus: Map<String, String>,
    onToggleLike: (ImportedItemUi) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val pagerState = rememberPagerState(initialPage = initialIndex, pageCount = { items.size })
    val hazeState = remember { HazeState() }

    BackHandler(onBack = onDismiss)

    var chromeVisible by remember { mutableStateOf(true) }
    var recipeExpanded by remember { mutableStateOf(false) }
    var syncToastStem by remember { mutableStateOf<String?>(null) }
    var syncToastNonce by remember { mutableStateOf(0) }

    val currentItem = items[pagerState.currentPage.coerceIn(0, items.lastIndex)]
    val currentStemKey = currentItem.stem.uppercase(Locale.US)
    val currentLiked = likedStems.contains(currentStemKey)
    val currentSyncState = syncStatus[currentStemKey]

    LaunchedEffect(syncToastNonce) {
        if (syncToastNonce > 0) {
            delay(2_400L)
            syncToastStem = null
        }
    }

    var ambientBmp by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(currentItem.previewPath) {
        ambientBmp = currentItem.previewPath?.let { ThumbCache.load(it, maxDimPx = 320) }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF0A0A0B)),
    ) {
        // Source layer blurred in real time by all floating Haze frosted-glass pills
        Box(
            modifier = Modifier
                .fillMaxSize()
                .hazeSource(state = hazeState),
        ) {
            // Soft ambient blurred photo fill behind the image (Monolith wallpaper aesthetic)
            Crossfade(
                targetState = ambientBmp,
                animationSpec = tween(280),
                label = "ambientBg",
                modifier = Modifier.fillMaxSize(),
            ) { bg ->
                if (bg != null) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        Image(
                            bitmap = bg,
                            contentDescription = null,
                            contentScale = ContentScale.Crop,
                            modifier = Modifier
                                .fillMaxSize()
                                .blur(56.dp),
                        )
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(Color(0xFF09090B).copy(alpha = 0.56f)),
                        )
                    }
                }
            }

            HorizontalPager(
                state = pagerState,
                beyondViewportPageCount = 1,
                pageSpacing = 16.dp,
                modifier = Modifier.fillMaxSize(),
            ) { page ->
                val pageItem = items[page]
                var fullBmp by remember(pageItem.previewPath) { mutableStateOf<ImageBitmap?>(null) }
                var zoomed by remember(page) { mutableStateOf(false) }
                val scale by animateFloatAsState(
                    targetValue = if (zoomed) 2.2f else 1f,
                    animationSpec = spring(
                        dampingRatio = Spring.DampingRatioNoBouncy,
                        stiffness = Spring.StiffnessMediumLow,
                    ),
                    label = "photoZoom",
                )

                    LaunchedEffect(pageItem.previewPath) {
                        fullBmp = pageItem.previewPath?.let { ThumbCache.load(it, maxDimPx = 1800) }
                    }

                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .pointerInput(page) {
                                detectTapGestures(
                                    onTap = { chromeVisible = !chromeVisible },
                                    onDoubleTap = { zoomed = !zoomed },
                                )
                            },
                        contentAlignment = Alignment.Center,
                    ) {
                        val bmp = fullBmp
                        if (bmp != null) {
                            Image(
                                bitmap = bmp,
                                contentDescription = pageItem.stem,
                                contentScale = ContentScale.Fit,
                                modifier = Modifier
                                    .fillMaxSize()
                                    .graphicsLayer {
                                        scaleX = scale
                                        scaleY = scale
                                    },
                            )
                        } else {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                if (pageItem.hasVideo) {
                                    Icon(
                                        imageVector = Icons.Rounded.Movie,
                                        contentDescription = null,
                                        tint = Color(0xFFD2CBC0),
                                        modifier = Modifier.size(44.dp),
                                    )
                                }
                                Text(
                                    text = if (pageItem.hasVideo) "Video saved to Movies/Fuji Bridge" else "Loading frame…",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = Color(0xFFD2CBC0),
                                )
                            }
                        }
                    }
                }
            }

            // Floating Top Frosted-Glass Chrome
            AnimatedVisibility(
                visible = chromeVisible,
                enter = fadeIn() + slideInVertically { -it / 2 },
                exit = fadeOut() + slideOutVertically { -it / 2 },
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    FrostedGlassPill(hazeState = hazeState) {
                        Row(
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = currentItem.stem,
                                color = Color(0xFFF4F4F5),
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                text = "${pagerState.currentPage + 1}/${items.size}",
                                style = MaterialTheme.typography.labelSmall,
                                color = Color(0xFFD2CBC0),
                            )
                            val badge = when {
                                currentItem.hasVideo -> "MOV"
                                currentItem.hasJpeg && currentItem.hasRaw -> "J+R"
                                currentItem.hasRaw -> "RAW"
                                else -> "JPG"
                            }
                            Text(
                                text = badge,
                                style = MaterialTheme.typography.labelSmall,
                                color = Color(0xFF86AEE4),
                            )
                        }
                    }

                    FrostedCircleButton(
                        hazeState = hazeState,
                        icon = Icons.Rounded.Close,
                        contentDescription = "Close",
                        onClick = onDismiss,
                    )
                }
            }

            // Subtle floating Prev / Next buttons on left/right edges when multiple photos exist
            AnimatedVisibility(
                visible = chromeVisible && items.size > 1,
                enter = fadeIn(),
                exit = fadeOut(),
                modifier = Modifier
                    .align(Alignment.Center)
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (pagerState.currentPage > 0) {
                        FrostedCircleButton(
                            hazeState = hazeState,
                            icon = Icons.Rounded.ChevronLeft,
                            contentDescription = "Previous photo",
                            size = 38.dp,
                            onClick = {
                                scope.launch {
                                    pagerState.animateScrollToPage(pagerState.currentPage - 1)
                                }
                            },
                        )
                    } else {
                        Spacer(Modifier.size(38.dp))
                    }

                    if (pagerState.currentPage < items.lastIndex) {
                        FrostedCircleButton(
                            hazeState = hazeState,
                            icon = Icons.Rounded.ChevronRight,
                            contentDescription = "Next photo",
                            size = 38.dp,
                            onClick = {
                                scope.launch {
                                    pagerState.animateScrollToPage(pagerState.currentPage + 1)
                                }
                            },
                        )
                    } else {
                        Spacer(Modifier.size(38.dp))
                    }
                }
            }

            // Floating Bottom Frosted-Glass Recipe Card + Action Dock (clear of nav bar!)
            AnimatedVisibility(
                visible = chromeVisible,
                enter = fadeIn() + slideInVertically { it / 2 },
                exit = fadeOut() + slideOutVertically { it / 2 },
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 14.dp),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .animateContentSize(
                            animationSpec = spring(
                                dampingRatio = Spring.DampingRatioNoBouncy,
                                stiffness = Spring.StiffnessMediumLow,
                            ),
                        ),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    if (recipeExpanded && currentItem.recipeText.isNotEmpty()) {
                        val tokens = remember(currentItem.recipeText) {
                            currentItem.recipeText
                                .split("·", "•")
                                .map { it.trim() }
                                .filter { it.isNotEmpty() }
                        }
                        FrostedGlassPill(
                            hazeState = hazeState,
                            cornerRadius = 22.dp,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text(
                                        text = currentItem.film.ifEmpty { "Fujifilm Recipe" },
                                        color = Color(0xFFF4F4F5),
                                        fontSize = 15.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                    Text(
                                        text = "MAKERNOTE 0x927C",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = Color(0xFFD2CBC0),
                                        letterSpacing = 0.6.sp,
                                    )
                                }
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    tokens.drop(if (currentItem.film.isNotEmpty() && tokens.firstOrNull().equals(currentItem.film, true)) 1 else 0)
                                        .forEach { token ->
                                            Box(
                                                modifier = Modifier
                                                    .clip(RoundedCornerShape(999.dp))
                                                    .background(Color(0xFFEAE5DC).copy(alpha = 0.12f))
                                                    .border(
                                                        0.75.dp,
                                                        Color(0xFFEAE5DC).copy(alpha = 0.20f),
                                                        RoundedCornerShape(999.dp),
                                                    )
                                                    .padding(horizontal = 10.dp, vertical = 5.dp),
                                            ) {
                                                Text(
                                                    text = token,
                                                    color = Color(0xFFF0ECE4),
                                                    fontSize = 11.5.sp,
                                                )
                                            }
                                        }
                                }
                            }
                        }
                    }

                    // Subtle floating frosted Folio sync status pill (shown briefly on toggle)
                    AnimatedVisibility(
                        visible = syncToastStem == currentStemKey && currentSyncState != null,
                        enter = fadeIn(tween(150)) + slideInVertically { it / 3 },
                        exit = fadeOut(tween(220)),
                    ) {
                        val isSynced = currentSyncState == FolioSyncBridge.STATUS_SYNCED
                        val isError = currentSyncState == FolioSyncBridge.STATUS_ERROR
                        val pillColor = when {
                            isSynced -> Color(0xFF199E70)
                            isError -> Color(0xFFE05D5D)
                            else -> Color(0xFFD9B23A)
                        }
                        val pillLabel = when {
                            isSynced -> "Synced to Folio"
                            isError -> "Folio sync failed"
                            else -> "Queued for Folio"
                        }
                        FrostedGlassPill(hazeState = hazeState) {
                            Row(
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(7.dp),
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(6.dp)
                                        .clip(CircleShape)
                                        .background(pillColor),
                                )
                                Text(
                                    text = pillLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = pillColor,
                                )
                            }
                        }
                    }

                    // Floating Monolith-style frosted dock bar
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        FrostedGlassPill(
                            hazeState = hazeState,
                            modifier = Modifier.orbPressClickable(
                                enabled = currentItem.recipeText.isNotEmpty(),
                            ) {
                                recipeExpanded = !recipeExpanded
                            },
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Tune,
                                    contentDescription = "Recipe",
                                    tint = if (recipeExpanded) Color(0xFF86AEE4) else Color(0xFFF0ECE4),
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    text = currentItem.film.ifEmpty { currentItem.sizeLabel },
                                    color = Color(0xFFF4F4F5),
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                if (currentItem.film.isNotEmpty()) {
                                    Box(
                                        modifier = Modifier
                                            .width(1.dp)
                                            .height(12.dp)
                                            .background(Color(0xFFEAE5DC).copy(alpha = 0.25f)),
                                    )
                                    Text(
                                        text = currentItem.sizeLabel,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = Color(0xFFD2CBC0),
                                    )
                                }
                            }
                        }

                        FrostedCircleButton(
                            hazeState = hazeState,
                            icon = if (currentLiked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                            contentDescription = if (currentLiked) "Remove from Folio favorites" else "Favorite in Folio",
                            tint = if (currentLiked) Color(0xFFEF7F8B) else Color(0xFFF4F4F5),
                            borderColor = if (currentLiked) {
                                Color(0xFFEF7F8B).copy(alpha = 0.45f)
                            } else {
                                Color(0xFFEAE5DC).copy(alpha = 0.20f)
                            },
                            onClick = {
                                syncToastStem = currentStemKey
                                syncToastNonce += 1
                                onToggleLike(currentItem)
                            },
                        )

                        FrostedCircleButton(
                            hazeState = hazeState,
                            icon = Icons.Rounded.Share,
                            contentDescription = "Share photo",
                            onClick = { shareImportedItem(context, currentItem) },
                        )
                }
            }
        }
    }
}

@Composable
private fun FrostedGlassPill(
    hazeState: HazeState,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 999.dp,
    borderColor: Color = Color(0xFFEAE5DC).copy(alpha = 0.20f),
    content: @Composable () -> Unit,
) {
    val shape = RoundedCornerShape(cornerRadius)
    val style = remember {
        HazeStyle(
            backgroundColor = Color(0xFF161413),
            tint = HazeTint(Color(0xFF161413).copy(alpha = 0.48f)),
            blurRadius = 22.dp,
            noiseFactor = 0.03f,
        )
    }
    Box(
        modifier = modifier
            .clip(shape)
            .hazeEffect(state = hazeState, style = style)
            .border(0.75.dp, borderColor, shape),
    ) {
        content()
    }
}

@Composable
private fun FrostedCircleButton(
    hazeState: HazeState,
    icon: ImageVector,
    contentDescription: String,
    size: Dp = 42.dp,
    tint: Color = Color(0xFFF4F4F5),
    borderColor: Color = Color(0xFFEAE5DC).copy(alpha = 0.20f),
    onClick: () -> Unit,
) {
    FrostedGlassPill(
        hazeState = hazeState,
        cornerRadius = 999.dp,
        borderColor = borderColor,
        modifier = Modifier
            .size(size)
            .orbPressClickable(onClick = onClick),
    ) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Icon(
                imageVector = icon,
                contentDescription = contentDescription,
                tint = tint,
                modifier = Modifier.size(20.dp),
            )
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
