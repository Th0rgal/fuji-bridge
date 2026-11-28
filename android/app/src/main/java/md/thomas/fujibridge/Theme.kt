package md.thomas.fujibridge

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

data class FujiPalette(
    val bg: Color,
    val surface: Color,
    val surfaceElevated: Color,
    val border: Color,
    val fgStrong: Color,
    val fg: Color,
    val fgMuted: Color,
    val fgSubtle: Color,
    val good: Color,
    val bad: Color,
    val badWash: Color,
    val accent: Color,
    val amber: Color,
)

val FujiDarkPalette = FujiPalette(
    bg = Color(0xFF141414),
    surface = Color(0xFF1A1918),
    surfaceElevated = Color(0xFF212121),
    border = Color(0xFF2B2B2B),
    fgStrong = Color(0xFFE6E6E5),
    fg = Color(0xFFD8D8D7),
    fgMuted = Color(0xFF9A9A98),
    fgSubtle = Color(0xFF6C6C6B),
    good = Color(0xFF199E70),
    bad = Color(0xFFE05D5D),
    badWash = Color(0xFF2A1A13),
    accent = Color(0xFF86AEE4),
    amber = Color(0xFFC98500),
)

val FujiLightPalette = FujiPalette(
    bg = Color(0xFFFBFAF6),
    surface = Color(0xFFF3F1EB),
    surfaceElevated = Color(0xFFE9E5DB),
    border = Color(0xFFE0DFD9),
    fgStrong = Color(0xFF171614),
    fg = Color(0xFF26231E),
    fgMuted = Color(0xFF5C574D),
    fgSubtle = Color(0xFF8A8478),
    good = Color(0xFF10855B),
    bad = Color(0xFFCC3B3B),
    badWash = Color(0xFFFCEFE8),
    accent = Color(0xFF2D6FD1),
    amber = Color(0xFFB37400),
)

val LocalFujiPalette = staticCompositionLocalOf { FujiDarkPalette }

private val FujiTypography = Typography(
    headlineSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
        letterSpacing = (-0.3).sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 15.sp,
        lineHeight = 20.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    labelMedium = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = "tnum",
    ),
    labelSmall = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Normal,
        fontSize = 11.sp,
        lineHeight = 15.sp,
        fontFeatureSettings = "tnum",
    ),
)

@Composable
fun FujiBridgeTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val pal = if (darkTheme) FujiDarkPalette else FujiLightPalette
    val scheme = if (darkTheme) {
        darkColorScheme(
            primary = pal.fgStrong,
            onPrimary = pal.bg,
            background = pal.bg,
            onBackground = pal.fgStrong,
            surface = pal.surface,
            onSurface = pal.fgStrong,
            outline = pal.border,
            error = pal.bad,
        )
    } else {
        lightColorScheme(
            primary = pal.fgStrong,
            onPrimary = pal.bg,
            background = pal.bg,
            onBackground = pal.fgStrong,
            surface = pal.surface,
            onSurface = pal.fgStrong,
            outline = pal.border,
            error = pal.bad,
        )
    }
    CompositionLocalProvider(LocalFujiPalette provides pal) {
        MaterialTheme(
            colorScheme = scheme,
            typography = FujiTypography,
            content = content,
        )
    }
}
