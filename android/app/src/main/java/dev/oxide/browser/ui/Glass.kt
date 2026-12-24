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
import androidx.compose.runtime.neverEqualPolicy
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Matrix
import androidx.compose.ui.graphics.asComposeRenderEffect
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp

/** Mitschnitt dessen, was hinter den Glasflächen liegt. */
class Backdrop(val layer: GraphicsLayer) {
    /** Lage auf dem Bildschirm; auch gleiche Koordinaten melden, weil sich dahinter Ebenen bewegt haben können. */
    var at by mutableStateOf<LayoutCoordinates?>(null, neverEqualPolicy())
}

@Composable
fun rememberBackdrop(): Backdrop {
    val layer = rememberGraphicsLayer()
    return remember(layer) { Backdrop(layer) }
}

/** Zeichnet den Inhalt normal und schneidet ihn zugleich für [glass] mit. */
fun Modifier.capture(backdrop: Backdrop) = onGloballyPositioned { backdrop.at = it }.drawWithContent {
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
uniform float rim;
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
    c = mix(half3(grey), c, 1.5) + half(t * t * t * rim);
    return half4(clamp(c, 0., 1.), 1.);
}
"""

/** Hält den übersetzten Shader, damit eine wachsende Fläche nur neue Maße setzt. */
@RequiresApi(31)
private class Frost(private val radius: Float, private val depth: Float, blur: Float, private val rim: Float) {
    private val soft = RenderEffect.createBlurEffect(blur, blur, Shader.TileMode.CLAMP)
    private val lens = if (Build.VERSION.SDK_INT >= 33) RuntimeShader(LENS) else null
    private var size = Size.Zero

    fun applyTo(layer: GraphicsLayer, next: Size) {
        if (next == size) return
        size = next
        layer.renderEffect = (if (Build.VERSION.SDK_INT >= 33 && lens != null) bend(lens) else soft).asComposeRenderEffect()
    }

    @RequiresApi(33)
    private fun bend(lens: RuntimeShader): RenderEffect {
        lens.setFloatUniform("size", size.width, size.height)
        lens.setFloatUniform("radius", radius.coerceAtMost(size.minDimension / 2))
        lens.setFloatUniform("depth", depth)
        lens.setFloatUniform("rim", rim)
        return RenderEffect.createChainEffect(RenderEffect.createRuntimeShaderEffect(lens, "content"), soft)
    }
}

/** NUR ZUM MESSEN, kommt wieder raus: Bits schalten Effekte ab. */
object Probe { var off = 0; fun has(bit: Int) = off and bit != 0 }

/** Echtes Milchglas über dem mitgeschnittenen Hintergrund, mit Lichtkante. */
fun Modifier.glass(backdrop: Backdrop, radius: Dp): Modifier = composed {
    val palette = LocalPalette.current
    val density = LocalDensity.current
    val layer = rememberGraphicsLayer()
    val shape = RoundedCornerShape(radius)
    var at by remember { mutableStateOf<LayoutCoordinates?>(null, neverEqualPolicy()) }
    val matrix = remember { Matrix() }
    val frost = remember(density, radius, palette) { if (Build.VERSION.SDK_INT >= 31) with(density) { Frost(radius.toPx(), 18.dp.toPx(), 14.dp.toPx(), if (palette.dark) .07f else -.09f) } else null }
    val edge = remember(palette) { edgeLight(palette) }
    this
        .onGloballyPositioned { at = it }
        // Der weiche Schatten löst helles Glas von hellen Seiten.
        .shadow(if (Probe.has(4)) 0.dp else 12.dp, shape, clip = false, ambientColor = Color.Black.copy(alpha = .5f), spotColor = Color.Black.copy(alpha = .5f))
        .clip(shape)
        .drawWithContent {
            if (Build.VERSION.SDK_INT >= 31 && frost != null && size.minDimension > 1 && !Probe.has(8)) {
                frost.applyTo(layer, size)
                layer.record(IntSize(size.width.toInt(), size.height.toInt())) {
                    drawRect(palette.ink)
                    val (from, to) = backdrop.at to at
                    if (from?.isAttached == true && to?.isAttached == true) {
                        // Über die Matrix stimmt der Ausschnitt auch, während Seite oder Leiste skaliert sind.
                        to.transformFrom(from, matrix)
                        withTransform({ transform(matrix) }) { drawLayer(backdrop.layer) }
                    }
                }
                drawLayer(layer)
            } else {
                drawRect(palette.ink.copy(alpha = .82f))
            }
            drawRect(palette.glass)
            drawContent()
        }
        .border(1.dp, edge, shape)
}

private fun edgeLight(p: Palette) = Brush.verticalGradient(
    if (p.dark) listOf(Color.White.copy(alpha = .42f), Color.White.copy(alpha = .02f), Color.White.copy(alpha = .16f))
    else listOf(Color.White, p.fg.copy(alpha = .08f), p.fg.copy(alpha = .2f)),
)

/** Einfache Glasfläche innerhalb einer bereits verglasten Ebene. */
fun Modifier.pane(radius: Dp): Modifier = composed {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(radius)
    clip(shape).background(p.fill).border(1.dp, p.line.copy(alpha = .12f), shape)
}

/**
 * Zieht die oberste Pixelzeile der Seite nach oben. An der Kante exakt, darüber zunehmend verstreut
 * abgetastet: Farben und Verläufe laufen nahtlos weiter, Text löst sich auf statt lesbar zu bleiben.
 */
private const val EXTEND = """
uniform shader content;
uniform float2 size;
half4 main(float2 p) {
    float t = 1. - p.y / size.y;
    half4 sum = half4(0.);
    float total = 0.;
    for (int i = -12; i <= 12; i++) {
        float x = float(i) / 12.;
        float w = exp(-x * x * 2.5);
        float2 s = float2(p.x + x * t * size.y * .6, .5 + t * size.y * .15 * fract(float(i + 12) * .618));
        sum += content.eval(float2(clamp(s.x, .5, size.x - .5), s.y)) * half(w);
        total += w;
    }
    return sum / half(total);
}
"""

/** Lässt die Seite unter die Statusleiste „weiterfließen“, sodass kein Balken entsteht. */
fun Modifier.flowUnderStatusBar(backdrop: Backdrop, inset: Float, fallback: Color): Modifier = composed {
    if (Build.VERSION.SDK_INT < 33 || inset <= 0 || Probe.has(1)) return@composed background(fallback)
    val layer = rememberGraphicsLayer()
    val shader = remember { RuntimeShader(EXTEND) }
    val width = remember(inset) { floatArrayOf(0f) }
    drawWithContent {
        drawRect(fallback)
        if (width[0] != size.width) {
            width[0] = size.width
            shader.setFloatUniform("size", size.width, inset)
            layer.renderEffect = RenderEffect.createRuntimeShaderEffect(shader, "content").asComposeRenderEffect()
        }
        layer.record(IntSize(size.width.toInt(), inset.toInt())) {
            drawRect(fallback)
            drawLayer(backdrop.layer)
        }
        drawLayer(layer)
        drawContent()
    }
}
