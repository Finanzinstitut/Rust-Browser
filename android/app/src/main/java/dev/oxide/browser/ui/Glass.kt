package dev.oxide.browser.ui

import android.graphics.RenderEffect
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asComposeRenderEffect
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp

/** Mitschnitt dessen, was hinter den Glasflächen liegt. */
class Backdrop(val layer: GraphicsLayer) {
    var origin by mutableStateOf(Offset.Zero)
}

@Composable
fun rememberBackdrop(): Backdrop {
    val layer = rememberGraphicsLayer()
    return remember(layer) { Backdrop(layer) }
}

/** Zeichnet den Inhalt normal und schneidet ihn zugleich für [glass] mit. */
fun Modifier.capture(backdrop: Backdrop) = onGloballyPositioned { backdrop.origin = it.positionInRoot() }.drawWithContent {
    backdrop.layer.record { this@drawWithContent.drawContent() }
    drawLayer(backdrop.layer)
}

/**
 * Linsenverzerrung am Rand einer abgerundeten Fläche: Licht wird dort nach innen gebrochen wie
 * bei einem dicken Glasstück, dazu etwas mehr Sättigung.
 */
private const val LENS = """
uniform shader content;
uniform float2 size;
uniform float radius;
uniform float depth;
float sdf(float2 p) {
    float2 q = abs(p - size * .5) - size * .5 + radius;
    return length(max(q, 0.)) + min(max(q.x, q.y), 0.) - radius;
}
half4 main(float2 p) {
    float t = clamp(1. + sdf(p) / depth, 0., 1.);
    float2 n = float2(sdf(p + float2(1., 0.)) - sdf(p - float2(1., 0.)), sdf(p + float2(0., 1.)) - sdf(p - float2(0., 1.)));
    n = n / max(length(n), .001);
    float bend = t * t * t * depth * 1.4;
    float2 s = clamp(p - n * bend, float2(1.), size - 1.);
    half3 c = half3(content.eval(s - n * t).r, content.eval(s).g, content.eval(s + n * t).b);
    half grey = dot(c, half3(.299, .587, .114));
    c = mix(half3(grey), c, 1.5) + half(t * t * t * .07);
    return half4(clamp(c, 0., 1.), 1.);
}
"""

@RequiresApi(33)
private fun lens(size: Size, radius: Float, depth: Float) = RuntimeShader(LENS).apply {
    setFloatUniform("size", size.width, size.height)
    setFloatUniform("radius", radius.coerceAtMost(size.minDimension / 2))
    setFloatUniform("depth", depth)
}

private fun glassEffect(size: Size, radius: Float, depth: Float, blur: Float): RenderEffect? {
    if (Build.VERSION.SDK_INT < 31) return null
    val soft = RenderEffect.createBlurEffect(blur, blur, Shader.TileMode.CLAMP)
    if (Build.VERSION.SDK_INT < 33) return soft
    return RenderEffect.createChainEffect(RenderEffect.createRuntimeShaderEffect(lens(size, radius, depth), "content"), soft)
}

/** Echtes Milchglas über dem mitgeschnittenen Hintergrund, mit Lichtkante. */
fun Modifier.glass(backdrop: Backdrop, radius: Dp, tint: Color? = null, blur: Dp = 14.dp): Modifier = composed {
    val palette = LocalPalette.current
    val density = LocalDensity.current
    val layer = rememberGraphicsLayer()
    val shape = RoundedCornerShape(radius)
    var position by remember { mutableStateOf(Offset.Zero) }
    val effectFor = remember { arrayOf(Size.Zero) }
    this
        .onGloballyPositioned { position = it.positionInRoot() }
        .clip(shape)
        .drawWithContent {
            if (Build.VERSION.SDK_INT >= 31 && size.minDimension > 1) {
                if (effectFor[0] != size) {
                    effectFor[0] = size
                    layer.renderEffect = with(density) { glassEffect(size, radius.toPx(), 18.dp.toPx(), blur.toPx()) }?.asComposeRenderEffect()
                }
                layer.record(IntSize(size.width.toInt(), size.height.toInt())) {
                    val shift = backdrop.origin - position
                    translate(shift.x, shift.y) { drawLayer(backdrop.layer) }
                }
                drawLayer(layer)
            } else {
                drawRect(palette.ink.copy(alpha = .82f))
            }
            drawRect(tint ?: palette.glass)
            drawContent()
        }
        .border(1.dp, edgeLight(palette), shape)
}

private fun edgeLight(p: Palette) = Brush.verticalGradient(
    listOf(Color.White.copy(alpha = if (p.dark) .42f else .95f), p.line.copy(alpha = .1f), Color.White.copy(alpha = if (p.dark) .16f else .6f)),
)

/** Einfache Glasfläche innerhalb einer bereits verglasten Ebene. */
fun Modifier.pane(radius: Dp, fill: Color? = null): Modifier = composed {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(radius)
    clip(shape).background(fill ?: p.fill).border(1.dp, p.line.copy(alpha = .12f), shape)
}

/**
 * Lässt die Seite unter die Statusleiste „weiterfließen“: der obere Rand wird gespiegelt und
 * weichgezeichnet fortgesetzt, sodass kein Balken entsteht.
 */
fun Modifier.flowUnderStatusBar(backdrop: Backdrop, inset: Float, fallback: Color): Modifier = composed {
    val layer = rememberGraphicsLayer()
    drawWithContent {
        drawRect(fallback)
        if (Build.VERSION.SDK_INT >= 31 && inset > 0) {
            layer.renderEffect = RenderEffect.createBlurEffect(inset * .22f, inset * .12f, Shader.TileMode.CLAMP).asComposeRenderEffect()
            layer.record(IntSize(size.width.toInt(), inset.toInt())) {
                drawRect(fallback)
                scale(1f, -1f, Offset(0f, inset)) { drawLayer(backdrop.layer) }
            }
            drawLayer(layer)
        }
        drawContent()
    }
}
