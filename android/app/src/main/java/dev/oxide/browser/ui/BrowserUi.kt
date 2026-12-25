package dev.oxide.browser.ui

import android.graphics.Bitmap
import android.os.Build
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.activity.BackEventCompat
import androidx.activity.compose.BackHandler
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imeAnimationTarget
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.zIndex
import dev.oxide.browser.Browser
import dev.oxide.browser.Native
import dev.oxide.browser.Offer
import dev.oxide.browser.Sheet
import dev.oxide.browser.Tab
import dev.oxide.browser.hostOf
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.launch
import org.json.JSONObject
import kotlin.math.abs
import androidx.core.graphics.get
import androidx.core.graphics.ColorUtils
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlin.math.sign

private fun Dp.toPx(density: Density) = with(density) { roundToPx() }

/** Lässt sanfte Verläufe stehen; springt die Farbe (Text, Logo, Bild), bleibt nur die mittlere Farbe der Zeile. */
private fun calm(row: Bitmap) {
    val c = IntArray(row.width) { row[it, 0] }
    fun jump(a: Int, b: Int) = intArrayOf(16, 8, 0).maxOf { abs((a shr it and 255) - (b shr it and 255)) }
    if ((1 until c.size).any { jump(c[it - 1], c[it]) > 24 }) row.eraseColor(c.sortedBy { ColorUtils.calculateLuminance(it) }[c.size / 2])
}

/** Lücke zwischen zwei Seiten beim Wischen zwischen Tabs. */
private val GAP = 18.dp

@Composable
fun OxideUi(browser: Browser) = BoxWithConstraints(Modifier.fillMaxSize().background(LocalPalette.current.ink)) {
    val p = LocalPalette.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val backdrop = rememberBackdrop()
    val height = constraints.maxHeight.toFloat()
    val step = constraints.maxWidth + with(density) { GAP.toPx() }

    val swipe = rememberSlide()
    val swiping by remember { derivedStateOf { swipe.value != 0f } }
    var next by remember { mutableStateOf<Tab?>(null) }
    // Zurück-Geste: 0 = nichts, 1 = ganz gezogen; Vorzeichen = Bildschirmseite.
    val pull = remember { Animatable(0f) }
    // Senkrechter Weg des Fingers dabei, in Pixeln.
    var pullY by remember { mutableFloatStateOf(0f) }
    val sheet = browser.sheet
    val depth = animateFloatAsState(if (sheet != null) 1f else 0f, smooth(), label = "depth")
    val keyboard = pageKeyboard(browser)
    // Webseiten zeichnet WebView über den Grafikchip selbst. Sie werden deshalb genau einmal und ohne
    // Effekt gezeichnet; mehrfach oder weichgezeichnet bringt das manche Grafiktreiber zum Absturz.
    val onPage = browser.current.url.isNotEmpty()
    SideEffect { backdrop.live = !onPage }

    suspend fun snapshot() {
        val tab = browser.current
        val bar = if (browser.flag("bar_top", false)) 0 else with(density) { 96.dp.roundToPx() }
        browser.activity.screenshot(bar)?.let { tab.thumb = it }
    }
    // Vorschaubild auch für Tabs, die man nie über die Leiste verlässt.
    LaunchedEffect(browser.current, browser.current.loading) {
        if (browser.current.loading) return@LaunchedEffect
        delay(900)
        browser.current.moved++ // Nachgeladenes kann den oberen Rand verändert haben.
        if (browser.sheet == null && browser.fullscreen == null && keyboard == 0 && swipe.value == 0f && pull.value == 0f) snapshot()
    }
    fun show(target: Sheet) {
        scope.launch {
            if (target == Sheet.Tabs) snapshot()
            browser.sheet = target
        }
    }

    /** Der angewischte Tab wird zum aktuellen; das Bild bleibt dabei stehen. */
    fun arrive() {
        val tab = next ?: return
        next = null
        val from = browser.tabs.indexOf(browser.current)
        val to = browser.tabs.indexOf(tab)
        if (to >= 0) browser.select(tab)
        swipe.set(if (abs(to - from) == 1) swipe.value + (to - from) * step else 0f)
    }

    Box(
        Modifier.fillMaxSize().graphicsLayer {
            // Anfangs schnell, dann zäher: schon ein kurzer Zug löst die Seite sichtbar vom Rand.
            val back = 1f - (1f - abs(pull.value).coerceAtMost(1f)).let { it * it }
            val depth = depth.value
            val s = 1f - .06f * depth - .16f * back
            scaleX = s
            scaleY = s
            translationX = sign(pull.value) * back * size.width * .1f
            translationY = pullY * back * .12f
            if (depth > .01f && !onPage && Build.VERSION.SDK_INT >= 31) {
                val r = 22.dp.toPx() * depth
                renderEffect = BlurEffect(r, r, TileMode.Clamp)
            }
            if (depth > 0f || back > 0f) {
                clip = true
                shape = RoundedCornerShape((36.dp.toPx() * maxOf(depth, (back * 2.5f).coerceAtMost(1f))))
            }
        },
    ) {
        Box(Modifier.fillMaxSize().capture(backdrop)) {
            val tabs = browser.tabs
            val index = tabs.indexOf(browser.current)
            Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value }) { PageArea(browser, browser.current, keyboard) { sheet == null && !swiping && pull.value == 0f && depth.value == 0f && browser.fullscreen == null } }
            if (swiping) {
                tabs.getOrNull(index - 1)?.let { Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value - step }) { Preview(it) } }
                tabs.getOrNull(index + 1)?.let { Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value + step }) { Preview(it) } }
            }
        }
    }
    // Ohne Weichzeichner (Android 10/11) muss der Schleier allein für Lesbarkeit sorgen.
    val veil = if (Build.VERSION.SDK_INT >= 31 && !onPage) .38f else .93f
    Box(Modifier.fillMaxSize().drawBehind { if (depth.value > 0f) drawRect(p.ink.copy(alpha = (veil * depth.value).coerceIn(0f, 1f))) })

    // „Zurück“ wischen: die Seite folgt dem Finger; am Anfang des Verlaufs übernimmt Android selbst
    // und zeigt die Vorschau des Startbildschirms. Pfeil und Vibration kommen vom System.
    PredictiveBackHandler(browser.canGoBack && sheet == null) { progress ->
        try {
            var start = Float.NaN
            progress.collect {
                if (start.isNaN()) start = it.touchY
                pullY = it.touchY - start
                pull.snapTo(if (it.swipeEdge == BackEventCompat.EDGE_LEFT) it.progress else -it.progress)
            }
            browser.back()
            pull.animateTo(0f, bouncy())
        } catch (e: CancellationException) {
            scope.launch { pull.animateTo(0f, bouncy()) }
            throw e
        }
    }

    AnimatedVisibility(sheet == null && browser.fullscreen == null, Modifier.fillMaxSize(), enter = fadeIn() + slideInVertically(bouncy()) { it / 8 }, exit = fadeOut() + slideOutVertically { it / 8 }) {
        // Die Leiste richtet sich nach der Seite darunter, nicht nach dem eingestellten Aussehen.
        val tab = browser.current
        Skin(if (tab.url.isEmpty()) p else paletteOn(Color(tab.color))) { Box(Modifier.fillMaxSize()) {
            BottomBar(
                browser, backdrop, height, keyboard > 0, ::show,
                onSwipeStart = {
                    // Schnell weitergewischt: der vorige Wechsel gilt, bevor der nächste beginnt.
                    if (next != null) arrive() else if (swipe.value == 0f) scope.launch { snapshot() }
                },
                onSwipe = { dx ->
                    val i = browser.tabs.indexOf(browser.current)
                    val x = swipe.value + dx
                    swipe.by(if ((x > 0 && i == 0) || (x < 0 && i == browser.tabs.lastIndex)) dx * .25f else dx)
                },
                onSwipeEnd = { velocity ->
                    val i = browser.tabs.indexOf(browser.current)
                    val projected = swipe.value + velocity * .18f
                    next = if (projected > step * .35f) browser.tabs.getOrNull(i - 1) else if (projected < -step * .35f) browser.tabs.getOrNull(i + 1) else null
                    if (next == null) swipe.glide(0f, velocity)
                    else {
                        haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
                        swipe.glide(if (projected > 0) step else -step, velocity, smooth(1f)) { arrive() }
                    }
                },
            )
        } }
    }
    Sheets(browser)
    Question(browser)
    browser.fullscreen?.let { view ->
        AndroidView({ FrameLayout(it).apply { setBackgroundColor(android.graphics.Color.BLACK) } }, Modifier.fillMaxSize(), update = { box ->
            if (view.parent !== box) {
                (view.parent as? ViewGroup)?.removeView(view)
                box.addView(view, FrameLayout.LayoutParams(-1, -1))
            }
        })
        BackHandler { browser.hideFullscreen() }
    }
    Notice(browser)
}

/** Statusleiste und Kamera-Ausschnitt; Letzterer bleibt auch bei ausgeblendeter Statusleiste. */
private val topInsets @Composable get() = WindowInsets.statusBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Top)

/**
 * Höhe der Tastatur, sofern die Seite selbst sie geöffnet hat – nicht die der Adresseingabe, die sich
 * beim Laden gerade schließt. Es zählt der Zielwert, damit die Seite nur einmal umbricht statt in jedem Bild.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun pageKeyboard(browser: Browser): Int {
    val target = WindowInsets.imeAnimationTarget.getBottom(LocalDensity.current)
    var own by remember { mutableStateOf(false) }
    LaunchedEffect(target > 0) { own = target > 0 && browser.sheet == null }
    LaunchedEffect(browser.sheet) { if (browser.sheet != null) own = false }
    return if (own && browser.sheet == null) target else 0
}

@Composable
private fun BoxScope.Notice(browser: Browser) {
    var last by remember { mutableStateOf("") }
    browser.notice?.let { last = it }
    AnimatedVisibility(
        browser.notice != null, Modifier.align(Alignment.TopCenter).windowInsetsPadding(topInsets).padding(top = 10.dp).zIndex(9f).semantics { liveRegion = LiveRegionMode.Polite },
        enter = slideInVertically(bouncy()) { -it * 2 } + scaleIn(bouncy(), .7f), exit = slideOutVertically { -it * 2 } + fadeOut(),
    ) {
        val p = LocalPalette.current
        Text(last, Modifier.padding(horizontal = 20.dp).clip(RoundedCornerShape(22.dp)).background(if (p.dark) Color(0xF02A2340) else Color(0xF7FFFFFF)).border(1.dp, p.fg.copy(alpha = .14f), RoundedCornerShape(22.dp)).padding(18.dp, 12.dp), fontWeight = FontWeight.Medium)
    }
}

/** Die Seite selbst: randlos, unter die Statusleiste weiterfließend und bis unter die Gestenleiste. */
@Composable
private fun PageArea(browser: Browser, tab: Tab, keyboard: Int, still: () -> Boolean) {
    val page = tab.page
    if (page == null || tab.url.isEmpty()) return StartPage(browser)
    val density = LocalDensity.current
    val insets = WindowInsets.statusBars
    val immersive = browser.flag("immersive", false)
    // Liegt die Leiste oben, beginnt die Seite darunter; darüber steht nur die Seitenfarbe.
    val bar = if (browser.flag("bar_top", false)) with(density) { 74.dp.toPx() } else 0f
    val top = bar + (if (immersive && bar == 0f) 0 else insets.getTop(density))
    Box(Modifier.fillMaxSize().background(animateColorAsState(Color(tab.color), label = "top").value).drawBehind {
        // Nur ohne Leiste: Sonst stünden sie, ihr Schatten oder ein Hinweis mit in der abgelesenen Zeile.
        if (bar == 0f) tab.edge?.let { drawImage(it, dstSize = IntSize(size.width.toInt(), ceil(top).toInt()), filterQuality = FilterQuality.Low) }
    }) {
        key(tab.id, page) {
            AndroidView(
                {
                    (page.parent as? ViewGroup)?.removeView(page)
                    page
                },
                Modifier.fillMaxSize().padding(top = with(density) { top.toDp() }, bottom = with(density) { keyboard.toDp() }),
            )
        }
        val nowStill by rememberUpdatedState(still)
        // Die oberste Zeile wird vom fertigen Bild abgelesen statt die Seite ein zweites Mal zu zeichnen.
        val settled = remember { mutableFloatStateOf(bar) }
        LaunchedEffect(tab, page, top) {
            if (bar > 0f) {
                settled.floatValue = bar
                tab.edge = null
                tab.edgeLight = null
                return@LaunchedEffect
            }
            if (settled.floatValue != bar) {
                delay(900) // Die Leiste gleitet erst noch nach unten.
                settled.floatValue = bar
            }
            snapshotFlow { listOf(tab.moved, tab.loading, tab.color, tab.url, nowStill()) }.conflate().collect {
                delay(70)
                if (top > 0f && nowStill() && tab.progress > .3f) browser.activity.readEdge(ceil(top).toInt() + if (tab.loading) 4.dp.toPx(density) else 1)?.let { row ->
                    if (!nowStill()) return@let
                    calm(row)
                    tab.edge = row.asImageBitmap()
                    tab.edgeLight = (0 until row.width).map { ColorUtils.calculateLuminance(row[it, 0]) }.average() > .4
                }
            }
        }
        val progress = remember(tab) { Animatable(0f) }
        LaunchedEffect(tab) {
            snapshotFlow { if (tab.loading) tab.progress.coerceAtLeast(.08f) else 1f }.collectLatest {
                // Neue Seite: von vorn beginnen statt rückwärts zu laufen.
                if (it < progress.value) progress.snapTo(0f)
                progress.animateTo(it, smooth())
            }
        }
        val glow = animateFloatAsState(if (tab.loading) 1f else 0f, label = "glow")
        Box(
            Modifier.fillMaxWidth().padding(top = with(density) { top.toDp() }).height(3.dp).drawBehind {
                if (glow.value > 0f) drawRoundRect(HotBrush, size = Size(size.width * progress.value, size.height), cornerRadius = CornerRadius(size.height), alpha = glow.value.coerceIn(0f, 1f))
            },
        )
    }
}

/** Standbild eines Nachbar-Tabs während des Wischens. */
@Composable
fun Preview(tab: Tab) {
    val thumb = tab.thumb
    val p = LocalPalette.current
    Box(Modifier.fillMaxSize().clip(RoundedCornerShape(28.dp)).background(if (tab.url.isEmpty()) p.ink else Color(tab.color)), Alignment.Center) {
        if (thumb != null) Image(thumb, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
        else Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Avatar(tab.host.ifEmpty { "Oxide" }, 64.dp, 22.dp)
            Text(tab.label, color = if (tab.url.isEmpty()) p.fg else Color(0xFF444050), maxLines = 1)
        }
    }
}

/** Lässt ein Symbol schrumpfen und gibt seinen Platz dabei frei. */
private fun Modifier.collapse(open: () -> Float) = layout { measurable, constraints ->
    val it = measurable.measure(constraints)
    val t = open().coerceIn(0f, 1f)
    val w = (it.width * t).roundToInt()
    layout(w, it.height) { it.placeWithLayer((w - it.width) / 2, 0) { alpha = t; scaleX = t; scaleY = t } }
}

/**
 * Die schwebende Leiste. Antippen: Adresse. Seitlich wischen: Tab wechseln. Nach oben wischen:
 * Tab-Übersicht. Nach unten wischen: Leiste schrumpft zum Griff. Gedrückt halten und ziehen: Leiste nach oben oder unten versetzen.
 */
@Composable
private fun BoxScope.BottomBar(
    browser: Browser, backdrop: Backdrop, height: Float, typing: Boolean, show: (Sheet) -> Unit,
    onSwipeStart: () -> Unit, onSwipe: (Float) -> Unit, onSwipeEnd: (Float) -> Unit,
) {
    val p = LocalPalette.current
    val haptic = LocalHapticFeedback.current
    val tab = browser.current
    val finding = browser.finding
    val atTop = browser.flag("bar_top", false)
    val compact = browser.barCompact && tab.url.isNotEmpty() && !finding
    val mini = browser.barMini && compact
    val wide = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.width.toDp() }
    // Diese Werte ändern sich beim Scrollen in jedem Bild und werden deshalb erst im Layout gelesen.
    val h = animateDpAsState(if (mini) 14.dp else if (compact) 38.dp else 60.dp, bouncy(), label = "h")
    val side = animateDpAsState(if (mini) (wide - 72.dp) / 2 else if (compact) wide / 4 else maxOf(14.dp, (wide - 560.dp) / 2), bouncy(), label = "side")
    val full = animateFloatAsState(if (compact) 0f else 1f, smooth(), label = "full")
    val slim by remember { derivedStateOf { full.value < .05f } }
    val move = rememberSlide()
    var moving by remember { mutableStateOf(false) }
    val lift by animateFloatAsState(if (moving) 1.06f else 1f, bouncy(), label = "lift")
    val top = topInsets
    val bottom = WindowInsets.navigationBars.union(WindowInsets.ime).only(WindowInsetsSides.Bottom)
    // Die Gesten laufen über Neuzusammensetzungen (Drehen!) hinweg weiter und brauchen aktuelle Werte.
    val nowShow by rememberUpdatedState(show)
    val nowStart by rememberUpdatedState(onSwipeStart)
    val nowSwipe by rememberUpdatedState(onSwipe)
    val nowEnd by rememberUpdatedState(onSwipeEnd)
    val nowHeight by rememberUpdatedState(height)
    val nowTop by rememberUpdatedState(top)
    val nowBottom by rememberUpdatedState(bottom)

    Column(
        Modifier.align(if (atTop) Alignment.TopCenter else Alignment.BottomCenter).fillMaxWidth()
            .then(if (atTop) Modifier.windowInsetsPadding(top).padding(top = 8.dp) else Modifier.windowInsetsPadding(bottom).padding(bottom = 10.dp))
            .graphicsLayer { translationY = move.value; scaleX = lift; scaleY = lift },
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (!atTop) Chips(browser, backdrop)
        // Beim Tippen in der Seite gehört der Platz über der Tastatur der Seite.
        AnimatedVisibility(!typing || finding, enter = fadeIn() + scaleIn(bouncy(), .9f) + expandVertically(clip = false), exit = fadeOut() + shrinkVertically(clip = false)) {
            Row(
                Modifier
                    .layout { measurable, c ->
                        val inset = side.value.roundToPx().coerceIn(0, c.maxWidth / 2)
                        val it = measurable.measure(Constraints.fixed(c.maxWidth - 2 * inset, h.value.roundToPx().coerceAtLeast(0)))
                        layout(c.maxWidth, it.height) { it.place(inset, 0) }
                    }
                    // Wischen ab dem linken oder rechten Ende der Leiste soll nicht als „Zurück“ gelten.
                    .systemGestureExclusion()
                    // Außen, damit Wischen und langes Drücken das Antippen zuerst abfangen können.
                    .press(!finding, .97f) { if (compact) { browser.barCompact = false; browser.barMini = false } else nowShow(Sheet.Search) }
                    // Vor dem Zuschnitt durch das Glas, damit auch der schmale Griff gut zu treffen ist.
                    .pointerInput(browser) {
                        var axis = 0
                        var up = 0f
                        val tracker = VelocityTracker()
                        detectDragGestures(
                            onDragStart = { axis = 0; up = 0f; tracker.resetTracking() },
                            onDragEnd = { if (axis == 1) nowEnd(tracker.calculateVelocity().x) },
                            onDragCancel = { if (axis == 1) nowEnd(0f) },
                        ) { change, drag ->
                            if (axis == 0) {
                                axis = if (abs(drag.x) > abs(drag.y)) 1 else 2
                                if (axis == 1) nowStart()
                            }
                            tracker.addPosition(change.uptimeMillis, change.position)
                            change.consume()
                            if (axis == 1) nowSwipe(drag.x) else if (axis == 2) {
                                up += if (browser.flag("bar_top", false)) drag.y else -drag.y
                                if (up > 34.dp.toPx()) {
                                    axis = 3
                                    haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                                    nowShow(Sheet.Tabs)
                                } else if (up < -26.dp.toPx() && browser.current.url.isNotEmpty() && !browser.finding) {
                                    axis = 3
                                    haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
                                    browser.barCompact = true
                                    browser.barMini = true
                                }
                            }
                        }
                    }
                    .pointerInput(browser) {
                        detectDragGesturesAfterLongPress(
                            onDragStart = { moving = true; haptic.performHapticFeedback(HapticFeedbackType.LongPress) },
                            onDragEnd = {
                                moving = false
                                val isTop = browser.flag("bar_top", false)
                                if (if (isTop) move.value > nowHeight * .3f else move.value < -nowHeight * .3f) {
                                    // Anker wechseln, ohne dass die Leiste springt; der Rest federt ein.
                                    val travel = nowHeight - nowTop.getTop(this) - nowBottom.getBottom(this) - (h.value + 18.dp).toPx()
                                    move.by(if (isTop) -travel else travel)
                                    browser.set("bar_top", !isTop)
                                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                }
                                move.glide(0f)
                            },
                            onDragCancel = { moving = false; move.glide(0f) },
                        ) { change, drag -> change.consume(); move.by(drag.y) }
                    }
                    .then(if (mini) Modifier.semantics { contentDescription = "Leiste einblenden" } else Modifier)
                    .glass(backdrop, 30.dp)
                    .padding(horizontal = 6.dp),
                Arrangement.SpaceBetween, Alignment.CenterVertically,
            ) {
                if (mini) return@Row
                if (finding) return@Row FindBar(browser)
                if (!slim) Box(Modifier.collapse { full.value }.width(48.dp), Alignment.Center) {
                    val count = browser.tabs.size
                    Box(Modifier.size(44.dp).semantics { contentDescription = if (count == 1) "Ein Tab offen" else "$count Tabs offen" }.press(scaleTo = .8f) { nowShow(Sheet.Tabs) }, Alignment.Center) {
                        Box(Modifier.size(25.dp).border(1.8.dp, p.fg, RoundedCornerShape(8.dp)).clearAndSetSemantics {}, Alignment.Center) {
                            AnimatedContent(count, transitionSpec = {
                                val d = if (targetState > initialState) 1 else -1
                                (slideInVertically(bouncy()) { it * d } + fadeIn()) togetherWith (slideOutVertically { -it * d } + fadeOut())
                            }, label = "count") { Text(if (it > 99) "∞" else "$it", fontSize = 12.sp, fontWeight = FontWeight.Bold) }
                        }
                    }
                }
                Row(Modifier.weight(1f), Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
                    if (tab.url.isEmpty()) {
                        Glyph(Ic.Search, null, size = 18.dp, tint = p.dim)
                        Text("Suchen oder Adresse", color = p.dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    } else {
                        val on = remember(tab.url, browser.settings["shield_off"], browser.settings["adblock"]) { Native.activeOn(tab.url) }
                        Glyph(Ic.Shield, if (on) "Werbeblocker an" else "Werbeblocker aus", size = 17.dp, tint = if (on) p.good else p.faint)
                        if (on && tab.blocked > 0 && !compact) Text("${tab.blocked}", color = p.good, fontSize = 12.5.sp, fontWeight = FontWeight.Bold)
                        Text((if (tab.url.startsWith("http:")) "⚠ " else "") + tab.host, Modifier.weight(1f, false), fontWeight = FontWeight.SemiBold, fontSize = if (compact) 13.sp else 15.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                if (!slim) Box(Modifier.collapse { full.value }.width(48.dp), Alignment.Center) { RoundButton(Ic.Menu, "Menü") { nowShow(Sheet.Menu) } }
            }
        }
        if (atTop) Chips(browser, backdrop)
    }
}

@Composable
private fun FindBar(browser: Browser) = Row(Modifier.fillMaxWidth().fillMaxHeight(), verticalAlignment = Alignment.CenterVertically) {
    var text by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Field(text, { text = it; browser.find(it) }, "Auf der Seite suchen", Modifier.weight(1f).focusRequester(focus).height(46.dp), Ic.Search)
    RoundButton(Ic.Back, "Vorheriger Treffer") { browser.current.page?.findNext(false) }
    RoundButton(Ic.Forward, "Nächster Treffer") { browser.current.page?.findNext(true) }
    RoundButton(Ic.Close, "Suche schließen") { browser.stopFind() }
}

private data class Chip(val mode: Int, val offer: Offer? = null, val logins: List<JSONObject> = emptyList())

/** Kurze Angebote direkt an der Leiste: anmelden oder Passwort speichern. */
@Composable
private fun Chips(browser: Browser, backdrop: Backdrop) {
    val tab = browser.current
    val origin = tab.loginOrigin
    var logins by remember { mutableStateOf<List<JSONObject>?>(null) }
    var locked by remember { mutableStateOf(false) }
    LaunchedEffect(tab, origin, tab.loginForms, browser.vaultUnlocked) {
        logins = null
        locked = false
        if (origin == null) return@LaunchedEffect
        val state = Native.call("vault_state") as JSONObject
        // Der Tresor kann sich zwischen beiden Aufrufen sperren.
        if (!state.getBoolean("unlocked")) return@LaunchedEffect run { locked = state.getBoolean("exists") }
        val found = runCatching { Native.list("vault_matches", "url" to origin) }.getOrNull().orEmpty()
        val own = found.filter { it.optBoolean("auto") }
        val pick = own.find { it.getString("id") == tab.loginUsed } ?: own.firstOrNull()
        if (pick != null && !tab.loginFilled) {
            browser.fill(pick.getString("id"), auto = true)
            // Gibt es nur dieses eine Konto, muss nichts mehr gefragt werden.
            if (found.size == 1) return@LaunchedEffect run { tab.loginOrigin = null }
        }
        logins = found
    }
    val offer = browser.offer
    val matches = logins.orEmpty()
    val chip = when {
        offer != null -> Chip(1, offer)
        origin != null && locked -> Chip(2)
        origin != null && matches.isNotEmpty() -> Chip(3, logins = matches)
        else -> Chip(0)
    }
    // Der ganze Zustand wandert mit, damit das verschwindende Angebot bis zuletzt seinen Inhalt zeigt.
    AnimatedContent(
        chip, contentKey = { it.mode }, label = "chips",
        transitionSpec = { (scaleIn(bouncy(), .8f, TransformOrigin(.5f, 1f)) + fadeIn()) togetherWith (scaleOut(targetScale = .85f) + fadeOut()) using SizeTransform(clip = false) },
    ) { c ->
        if (c.mode == 0) return@AnimatedContent Box(Modifier.fillMaxWidth())
        Row(Modifier.padding(horizontal = 14.dp, vertical = 8.dp).fillMaxWidth().glass(backdrop, 26.dp).padding(8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Glyph(Ic.Key, null, Modifier.padding(start = 8.dp), size = 20.dp)
            when (c.mode) {
                1 -> c.offer?.let { o ->
                    Column(Modifier.weight(1f)) {
                        Text(if (o.kind == "update") "Passwort aktualisieren?" else "Passwort speichern?", fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(o.user.ifEmpty { hostOf(o.url) }, color = LocalPalette.current.dim, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    RoundButton(Ic.Close, "Nicht speichern") { browser.offer = null }
                    GlassButton("Speichern", primary = true) { browser.saveOffer(o) }
                }
                2 -> {
                    Text("Login automatisch eintragen", Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    RoundButton(Ic.Close, "Schließen") { tab.loginOrigin = null }
                    GlassButton("Tresor öffnen", primary = true) {
                        // Nach dem Entsperren schließt sich der Tresor, und das Login wird eingesetzt.
                        browser.afterUnlock = {}
                        browser.sheet = Sheet.Vault
                    }
                }
                3 -> {
                    c.logins.take(2).forEach { l -> GlassButton(l.getString("username").ifEmpty { "Anmelden" }, Modifier.weight(1f)) { browser.fill(l.getString("id")) } }
                    RoundButton(Ic.Close, "Schließen") { tab.loginOrigin = null }
                }
            }
        }
    }
}
