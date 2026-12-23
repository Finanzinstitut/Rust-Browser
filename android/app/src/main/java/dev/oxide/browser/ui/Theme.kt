package dev.oxide.browser.ui

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp

class Palette(
    val dark: Boolean, val fg: Color, val ink: Color, val glass: Color, val line: Color, val fill: Color, val sheet: Color, val good: Color, val bad: Color,
) {
    val dim = fg.copy(alpha = .64f)
    val faint = fg.copy(alpha = .4f)
}

private val Dark = Palette(
    true, Color(0xFFF3F1FA), Color(0xFF110D1C), Color(0x8C1A1528), Color(0x33FFFFFF), Color(0x1CFFFFFF), Color(0xB31A1528), Color(0xFF4FE3A5), Color(0xFFFF8A9A),
)
private val Light = Palette(
    false, Color(0xFF1C1828), Color(0xFFF1ECFB), Color(0x8CFFFFFF), Color(0xB3FFFFFF), Color(0x14201838), Color(0xC7FBF9FF), Color(0xFF0F9E68), Color(0xFFD42A48),
)

val Hot = listOf(Color(0xFFFF7A5C), Color(0xFFE64F8A), Color(0xFFA55BFF))
val HotBrush = Brush.linearGradient(Hot)
val LocalPalette = staticCompositionLocalOf { Dark }

/** Federnd mit leichtem Überschwingen – für alles, was man anfasst. */
fun <T> bouncy() = spring<T>(dampingRatio = .68f, stiffness = 420f)
/** Federnd ohne Überschwingen – für Flächen und Größen. */
fun <T> smooth() = spring<T>(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = 380f)

@Composable
fun isDark(theme: Any?): Boolean = when (theme) {
    "light" -> false
    "auto" -> isSystemInDarkTheme()
    else -> true
}

@Composable
fun OxideTheme(theme: Any?, content: @Composable () -> Unit) {
    val p = if (isDark(theme)) Dark else Light
    val scheme = if (p.dark) darkColorScheme(primary = Hot[0], onSurface = p.fg) else lightColorScheme(primary = Hot[0], onSurface = p.fg)
    MaterialTheme(scheme) {
        CompositionLocalProvider(
            LocalPalette provides p,
            LocalContentColor provides p.fg,
            LocalTextStyle provides TextStyle(color = p.fg, fontSize = 15.sp),
            content = content,
        )
    }
}
