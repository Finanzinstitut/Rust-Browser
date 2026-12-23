package dev.oxide.browser.ui

import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

enum class Ic(private val path: String, private val filled: Boolean = false) {
    Back("M15 5l-7 7 7 7"), Forward("M9 5l7 7-7 7"), Reload("M20 12a8 8 0 1 1-2.5-5.8M20 3v5h-5"), Close("M6 6l12 12M18 6L6 18"), Plus("M12 5v14M5 12h14"),
    Shield("M12 3l7.500 3v5.500c0 4.600-3.100 8-7.500 9.500-4.400-1.500-7.500-4.900-7.500-9.500V6z"), Star("M12 3.500l2.600 5.400 5.900 .800-4.300 4.100 1 5.900L12 16.900l-5.200 2.800 1-5.900L3.500 9.700l5.900-.800z"),
    StarOn("M12 3.500l2.600 5.400 5.900 .800-4.300 4.100 1 5.900L12 16.900l-5.200 2.800 1-5.900L3.500 9.700l5.900-.800z", true),
    Down("M12 4v11M7 11l5 5 5-5M5 20h14"), Key("M8 11a5 5 0 1 1 0 10 5 5 0 0 1 0-10M11.700 12.300L20.500 3.500M16 8l3 3M18.500 5.500l2 2"),
    Menu("M5 8h14M5 16h9"), Search("M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M20 20l-4-4"), Clock("M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M12 7v5l3.500 2"),
    Home("M4 11l8-7 8 7v8.500h-5.500V14h-5v5.500H4z"), Book("M6 4h12v16.500l-6-4-6 4z"), Import("M12 3v10M8 9.500l4 4 4-4M4 14v4.500A2.500 2.500 0 0 0 6.500 21h11a2.500 2.500 0 0 0 2.500-2.500V14"),
    Gear("M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6M12 3v2.500M12 18.500V21M3 12h2.500M18.500 12H21M5.600 5.600l1.800 1.800M16.600 16.600l1.800 1.800M5.600 18.400l1.800-1.800M16.600 7.400l1.800-1.800"),
    Trash("M5 7h14M10 7V4.500h4V7M7 7l1 13h8l1-13"), Copy("M9 9h11v11H9zM5 15H4V4h11v1"), Eye("M2.500 12C6 6 18 6 21.500 12 18 18 6 18 2.500 12M12 9.500a2.500 2.500 0 1 1 0 5 2.500 2.500 0 0 1 0-5"),
    Lock("M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3"), Dice("M5 5h14v14H5zM9 9h.010M15 15h.010M12 12h.010M15 9h.010M9 15h.010"), File("M7 3h7l5 5v13H7zM14 3v5h5"),
    Share("M12 15V4M8 7.500l4-4 4 4M6 11H5v9.500h14V11h-1"), Desktop("M4 5h16v11H4zM9 20h6M12 16v4"), Finger("M7 18c-1.500-2-2-4-2-6a7 7 0 0 1 14 0v2M9 20c-1-2.500-1.500-5-1.500-8a4.500 4.500 0 0 1 9 0c0 3-.300 5-1 7M12 12c0 3.500 .500 6 1.500 8.500");

    val vector: ImageVector by lazy {
        ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).addPath(
            pathData = addPathNodes(path), stroke = SolidColor(Color.Black), strokeLineWidth = 1.8f, strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round, fill = if (filled) SolidColor(Color.Black) else null,
        ).build()
    }
}

@Composable
fun Glyph(icon: Ic, label: String?, modifier: Modifier = Modifier, size: Dp = 22.dp, tint: Color = LocalContentColor.current) {
    Icon(icon.vector, label, modifier.size(size), tint)
}
