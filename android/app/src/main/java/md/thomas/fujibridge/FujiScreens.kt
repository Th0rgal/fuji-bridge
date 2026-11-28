package md.thomas.fujibridge

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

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

data class ImportedItemUi(
    val stem: String,
    val hasJpeg: Boolean,
    val hasRaw: Boolean,
    val film: String,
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
    val latestScope: Int? = 25,
    val imported: List<ImportedItemUi> = emptyList(),
    val logs: List<String> = emptyList(),
    val backupSummary: String = "No camera backup yet",
)

@Composable
fun FujiBridgeRoot(
    state: FujiUiState,
    onImportUsb: () -> Unit,
    onWakeAndImportWifi: () -> Unit,
    onCancel: () -> Unit,
    onRefresh: () -> Unit,
    onBackupSettings: () -> Unit,
    onSelectFormat: (ImportFormatChoice) -> Unit,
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
                    text = state.format.label,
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
    onSelectScope: (Int?) -> Unit,
    onSelectTab: (AndroidNavTab) -> Unit,
) {
    val pal = LocalFujiPalette.current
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
                onSelectScope = onSelectScope,
            )

            when (state.navTab) {
                AndroidNavTab.PHOTOS -> ImportedList(state.imported)
                AndroidNavTab.RECIPES -> RecipesList(state.imported)
                AndroidNavTab.BACKUP -> BackupPanel(state.backupSummary, state.busy, onBackupSettings)
                AndroidNavTab.DIAGNOSTICS -> DiagnosticsLogList(state.logs)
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

            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ImportFormatChoice.entries.forEach { choice ->
                    val selected = state.format == choice
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .background(if (selected) pal.surfaceElevated else pal.bg)
                            .border(1.dp, if (selected) pal.accent else pal.border, RoundedCornerShape(6.dp))
                            .clickable(enabled = !state.busy) { onSelectFormat(choice) }
                            .padding(horizontal = 10.dp, vertical = 5.dp),
                    ) {
                        Text(
                            text = choice.label,
                            style = MaterialTheme.typography.labelMedium,
                            color = if (selected) pal.fgStrong else pal.fgMuted,
                        )
                    }
                }
                Spacer(Modifier.weight(1f))
                listOf(5 to "5", 25 to "25", 100 to "100", null to "All").forEach { (scope, label) ->
                    val selected = state.latestScope == scope
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .background(if (selected) pal.surfaceElevated else pal.bg)
                            .border(1.dp, if (selected) pal.fgMuted else pal.border, RoundedCornerShape(6.dp))
                            .clickable(enabled = !state.busy) { onSelectScope(scope) }
                            .padding(horizontal = 9.dp, vertical = 5.dp),
                    ) {
                        Text(
                            text = label,
                            style = MaterialTheme.typography.labelSmall,
                            color = if (selected) pal.fgStrong else pal.fgMuted,
                        )
                    }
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
private fun ImportedList(items: List<ImportedItemUi>) {
    val pal = LocalFujiPalette.current
    if (items.isEmpty()) {
        Text(
            text = "No imported frames yet. Files are saved to Pictures/Fuji Bridge.\nFor USB-C: set camera USB Mode to USB Card Reader.",
            style = MaterialTheme.typography.bodyMedium,
            color = pal.fgSubtle,
        )
        return
    }
    LazyColumn(
        verticalArrangement = Arrangement.spacedBy(8.dp),
        contentPadding = PaddingValues(bottom = 12.dp),
    ) {
        items(items, key = { it.stem }) { item ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(4.dp))
                    .background(pal.surface)
                    .border(1.dp, pal.border, RoundedCornerShape(4.dp))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(item.stem, style = MaterialTheme.typography.labelMedium, color = pal.fgStrong)
                    if (item.film.isNotEmpty()) {
                        Text(item.film, style = MaterialTheme.typography.bodyMedium, color = pal.fgMuted)
                    }
                }
                val badge = when {
                    item.hasJpeg && item.hasRaw -> "J+R"
                    item.hasRaw -> "RAW"
                    else -> "JPG"
                }
                Text(
                    text = "$badge · ${item.sizeLabel}",
                    style = MaterialTheme.typography.labelSmall,
                    color = if (item.hasRaw) pal.accent else pal.fgMuted,
                )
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
