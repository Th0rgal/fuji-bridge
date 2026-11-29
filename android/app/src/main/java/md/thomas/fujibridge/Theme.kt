package md.thomas.fujibridge

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

val FujiDisplaySerif = FontFamily(
    Font(R.font.orb_michelangelus_regular, FontWeight.Normal),
    Font(R.font.orb_michelangelus_bold, FontWeight.Bold),
)

val FujiBodySans = FontFamily(
    Font(R.font.orb_ibm_plex_sans_regular, FontWeight.Normal),
    Font(R.font.orb_ibm_plex_sans_medium, FontWeight.Medium),
    Font(R.font.orb_ibm_plex_sans_bold, FontWeight.SemiBold),
    Font(R.font.orb_ibm_plex_sans_bold, FontWeight.Bold),
)

val FujiMono = FontFamily(
    Font(R.font.orb_lilex_regular, FontWeight.Normal),
    Font(R.font.orb_lilex_medium, FontWeight.Medium),
    Font(R.font.orb_lilex_bold, FontWeight.Bold),
)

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
    amber = Color(0xFFD9B23A),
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
    amber = Color(0xFFC98500),
)

val LocalFujiPalette = staticCompositionLocalOf { FujiDarkPalette }

private val FujiTypography = Typography(
    headlineSmall = TextStyle(
        fontFamily = FujiDisplaySerif,
        fontWeight = FontWeight.Normal,
        fontSize = 24.sp,
        lineHeight = 28.sp,
        letterSpacing = (-0.2).sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FujiBodySans,
        fontWeight = FontWeight.Medium,
        fontSize = 15.sp,
        lineHeight = 20.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FujiBodySans,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    labelMedium = TextStyle(
        fontFamily = FujiMono,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = "tnum",
    ),
    labelSmall = TextStyle(
        fontFamily = FujiMono,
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

/**
 * Tactile Orb spring press modifier: scale 0.985f (stiffness 900f, damping 0.82f) + alpha 0.88f over 90ms.
 */
fun Modifier.orbPressClickable(
    enabled: Boolean = true,
    onPressDown: (() -> Unit)? = null,
    onClick: () -> Unit,
): Modifier = composed {
    val interactionSource = remember { MutableInteractionSource() }
    val isPressed by interactionSource.collectIsPressedAsState()
    LaunchedEffect(isPressed, enabled) {
        if (isPressed && enabled) onPressDown?.invoke()
    }
    val scale by animateFloatAsState(
        targetValue = if (isPressed) 0.985f else 1f,
        animationSpec = spring(dampingRatio = 0.82f, stiffness = 900f),
        label = "orbPressScale",
    )
    val alpha by animateFloatAsState(
        targetValue = if (isPressed) 0.88f else 1f,
        animationSpec = tween(durationMillis = 90),
        label = "orbPressAlpha",
    )
    this
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
            this.alpha = alpha
        }
        .clickable(
            interactionSource = interactionSource,
            indication = null,
            role = Role.Button,
            enabled = enabled,
            onClick = onClick,
        )
}
