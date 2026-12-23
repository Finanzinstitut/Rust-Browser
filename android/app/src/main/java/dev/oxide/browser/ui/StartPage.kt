package dev.oxide.browser.ui

import android.graphics.RuntimeShader
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.oxide.browser.Browser
import dev.oxide.browser.Native
import dev.oxide.browser.Sheet
import dev.oxide.browser.hostOf
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.text.NumberFormat
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.util.Locale

private const val AURORA = """
uniform float2 size;
uniform float time;
uniform float2 touch;
uniform float light;
half3 blob(float2 uv, float2 c, float r, half3 col) {
    float d = length((uv - c) * float2(1., size.y / size.x * .72)) / r;
    return col * half(exp(-d * d * 2.2));
}
half4 main(float2 p) {
    float2 uv = p / size;
    float2 pull = (touch - .5) * .12;
    uv += .03 * float2(sin(uv.y * 7. + time * .4), cos(uv.x * 6. + time * .3));
    half3 c = blob(uv, float2(.15 + .12 * sin(time * .21), .2 + .06 * cos(time * .17)) + pull, .62, half3(1., .42, .36));
    c += blob(uv, float2(.9 + .1 * cos(time * .19), .28 + .08 * sin(time * .23)) + pull * 1.5, .6, half3(.6, .28, 1.));
    c += blob(uv, float2(.65 + .16 * sin(time * .13), .9 + .05 * cos(time * .2)) - pull, .66, half3(.2, .32, 1.));
    c += blob(uv, float2(.1 + .1 * cos(time * .16), .78 + .07 * sin(time * .27)) - pull * 1.4, .45, half3(.05, .75, .66)) * .6;
    half3 dark = half3(.066, .05, .11) + c * .62;
    half3 bright = half3(.955, .935, .99) - (max(max(c.r, c.g), c.b) - c) * .42;
    float noise = fract(sin(dot(p, float2(12.99, 78.23))) * 43758.5) - .5;
    return half4(mix(dark, bright, light) + half(noise * .012), 1.);
}
"""

@RequiresApi(33)
private class Aurora {
    val shader = RuntimeShader(AURORA)
    val brush = ShaderBrush(shader)
}

/** Lebendiger Hintergrund, der dem Finger leicht folgt; hinter einer offenen Ebene steht er still. */
fun Modifier.aurora(running: Boolean): Modifier = composed {
    val p = LocalPalette.current
    if (Build.VERSION.SDK_INT < 33) {
        return@composed background(p.ink).background(Brush.linearGradient(Hot.map { it.copy(alpha = .35f) }))
    }
    val aurora = remember { Aurora() }
    var time by remember { mutableFloatStateOf(20f) }
    var touch by remember { mutableStateOf(Offset(.5f, .5f)) }
    var target by remember { mutableStateOf(Offset(.5f, .5f)) }
    LaunchedEffect(running) {
        if (!running) return@LaunchedEffect
        var last = withFrameMillis { it }
        while (true) {
            withFrameMillis {
                val dt = (it - last).coerceAtMost(100)
                last = it
                time += dt / 1000f
                touch += (target - touch) * (dt * .006f).coerceAtMost(1f)
            }
            // So langsam, dass 30 Bilder je Sekunde reichen, solange er keinem Finger folgt.
            if ((target - touch).getDistance() < .004f) delay(24)
        }
    }
    pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                val at = awaitPointerEvent().changes.first().position
                target = Offset(at.x / size.width, at.y / size.height)
            }
        }
    }.drawBehind {
        aurora.shader.setFloatUniform("size", size.width, size.height)
        aurora.shader.setFloatUniform("time", time)
        aurora.shader.setFloatUniform("touch", touch.x, touch.y)
        aurora.shader.setFloatUniform("light", if (p.dark) 0f else 1f)
        drawRect(aurora.brush)
    }
}

@Composable
fun StartPage(browser: Browser) = Box(Modifier.fillMaxSize().aurora(browser.sheet == null)) {
    val p = LocalPalette.current
    // Quer ist für Uhr und zwei Reihen kein Platz über der Leiste.
    val low = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() } < 520.dp
    var sites by remember { mutableStateOf<List<JSONObject>?>(null) }
    LaunchedEffect(Unit) { sites = Native.list("top_sites", "limit" to 8) }
    Column(Modifier.fillMaxSize().systemBarsPadding().padding(horizontal = 22.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Spacer(Modifier.weight(.9f))
        Clock()
        val hour = LocalTime.now().hour
        Text(if (hour < 5) "Gute Nacht" else if (hour < 11) "Guten Morgen" else if (hour < 18) "Guten Tag" else "Guten Abend", color = p.dim, fontSize = 17.sp)
        Spacer(Modifier.height(if (low) 16.dp else 44.dp))
        val list = sites
        if (list != null && list.isEmpty()) {
            GlassButton("Aus anderem Browser übernehmen", Modifier.enter(1), primary = true) { browser.sheet = Sheet.Import }
        }
        list.orEmpty().take(if (low) 4 else 8).chunked(4).forEachIndexed { row, group ->
            Row(Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(bottom = 18.dp), Arrangement.SpaceEvenly) {
                group.forEachIndexed { i, s ->
                    val url = s.getString("url")
                    val name = hostOf(url)
                    Column(Modifier.weight(1f).enter(row * 4 + i).press(scaleTo = .85f) { browser.go(url) }, Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
                        Avatar(name, 60.dp, 21.dp)
                        Text(name, Modifier.padding(horizontal = 4.dp), color = p.dim, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                repeat(4 - group.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        if (browser.blockedTotal > 0) {
            Row(Modifier.padding(top = 10.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Glyph(Ic.Shield, null, size = 17.dp, tint = p.good)
                Text(NumberFormat.getInstance(Locale.GERMANY).format(browser.blockedTotal), color = p.good, fontWeight = FontWeight.Bold)
                Text("Anfragen blockiert", color = p.dim)
            }
        }
        Spacer(Modifier.weight(1.2f))
    }
}

@Composable
private fun Clock() {
    var text by remember { mutableStateOf("") }
    LaunchedEffect(Unit) {
        while (true) {
            text = LocalTime.now().format(DateTimeFormatter.ofPattern("HH:mm"))
            delay(1000)
        }
    }
    Row {
        text.forEach { c ->
            AnimatedContent(c, transitionSpec = { (slideInVertically(bouncy()) { -it } + fadeIn()) togetherWith (slideOutVertically { it } + fadeOut()) }, label = "clock") {
                Text("$it", fontSize = 88.sp, fontWeight = FontWeight.Thin, letterSpacing = (-3).sp, color = LocalPalette.current.fg)
            }
        }
    }
}
