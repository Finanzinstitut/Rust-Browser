package dev.oxide.browser.ui

import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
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
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.zIndex
import dev.oxide.browser.Browser
import dev.oxide.browser.Native
import dev.oxide.browser.Sheet
import dev.oxide.browser.Tab
import dev.oxide.browser.hostOf
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject
import kotlin.math.abs

/** Lücke zwischen zwei Seiten beim Wischen zwischen Tabs. */
private val GAP = 18.dp

@Composable
fun OxideUi(browser: Browser) = BoxWithConstraints(Modifier.fillMaxSize().background(LocalPalette.current.ink)) {
    val p = LocalPalette.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val backdrop = rememberBackdrop()
    val width = constraints.maxWidth.toFloat()
    val height = constraints.maxHeight.toFloat()
    val gap = with(density) { GAP.toPx() }

    val swipe = remember { Animatable(0f) }
    // Zurück-Geste: 0 = nichts, 1 = ganz gezogen; Vorzeichen = Bildschirmseite.
    val pull = remember { Animatable(0f) }
    val sheet = browser.sheet
    val depth by animateFloatAsState(if (sheet != null) 1f else 0f, smooth(), label = "depth")

    suspend fun snapshot() {
        val tab = browser.current
        val bar = if (browser.flag("bar_top", false)) 0 else with(density) { 96.dp.roundToPx() }
        browser.activity.screenshot(bar)?.let { tab.thumb = it }
    }
    fun show(target: Sheet) {
        scope.launch {
            if (target == Sheet.Tabs) snapshot()
            browser.sheet = target
        }
    }

    Box(
        Modifier.fillMaxSize().graphicsLayer {
            val back = abs(pull.value)
            val s = 1f - .06f * depth - .1f * back
            scaleX = s
            scaleY = s
            translationX = pull.value * 26.dp.toPx()
            if (depth > .01f && android.os.Build.VERSION.SDK_INT >= 31) {
                val r = 22.dp.toPx() * depth
                renderEffect = BlurEffect(r, r, TileMode.Clamp)
            }
            if (depth > 0f || back > 0f) {
                clip = true
                shape = RoundedCornerShape((36.dp.toPx() * maxOf(depth, (back * 3).coerceAtMost(1f))))
            }
        },
    ) {
        Box(Modifier.fillMaxSize().capture(backdrop)) {
            val tabs = browser.tabs
            val index = tabs.indexOf(browser.current)
            Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value }) { PageArea(browser, browser.current) }
            if (swipe.value != 0f) {
                tabs.getOrNull(index - 1)?.let { Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value - width - gap }) { Preview(it) } }
                tabs.getOrNull(index + 1)?.let { Box(Modifier.fillMaxSize().graphicsLayer { translationX = swipe.value + width + gap }) { Preview(it) } }
            }
        }
    }
    if (depth > 0f) Box(Modifier.fillMaxSize().drawBehind { drawRect(p.ink.copy(alpha = .38f * depth)) })
    BackHint(pull.value)

    // „Zurück“ wischen: die Seite folgt dem Finger; am Anfang des Verlaufs übernimmt Android selbst
    // und zeigt die Vorschau des Startbildschirms.
    PredictiveBackHandler(browser.canGoBack && sheet == null) { progress ->
        try {
            var side = 1f
            var armed = false
            progress.collect {
                side = if (it.swipeEdge == androidx.activity.BackEventCompat.EDGE_LEFT) 1f else -1f
                pull.snapTo(side * it.progress)
                if (it.progress > .35f && !armed) { armed = true; haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate) }
            }
            browser.back()
            pull.animateTo(0f, bouncy())
        } catch (e: CancellationException) {
            scope.launch { pull.animateTo(0f, bouncy()) }
            throw e
        }
    }

    AnimatedVisibility(sheet == null && browser.fullscreen == null, Modifier.fillMaxSize(), enter = fadeIn() + slideInVertically(bouncy()) { it / 8 }, exit = fadeOut() + slideOutVertically { it / 8 }) {
        Box(Modifier.fillMaxSize()) {
            BottomBar(
                browser, backdrop, height, ::show,
                onSwipe = { dx ->
                    val i = browser.tabs.indexOf(browser.current)
                    val blocked = (dx + swipe.value > 0 && i == 0) || (dx + swipe.value < 0 && i == browser.tabs.lastIndex)
                    scope.launch { swipe.snapTo(swipe.value + if (blocked) dx * .25f else dx) }
                },
                onSwipeStart = { scope.launch { snapshot() } },
                onSwipeEnd = { velocity ->
                    val i = browser.tabs.indexOf(browser.current)
                    val projected = swipe.value + velocity * .18f
                    val target = when {
                        projected > width * .35f -> browser.tabs.getOrNull(i - 1)
                        projected < -width * .35f -> browser.tabs.getOrNull(i + 1)
                        else -> null
                    }
                    scope.launch {
                        if (target != null) {
                            haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
                            swipe.animateTo(if (projected > 0) width + gap else -width - gap, smooth(), velocity)
                            browser.select(target)
                            swipe.snapTo(0f)
                        } else swipe.animateTo(0f, bouncy(), velocity)
                    }
                },
            )
        }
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

@Composable
private fun BoxScope.Notice(browser: Browser) {
    var last by remember { mutableStateOf("") }
    browser.notice?.let { last = it }
    val top = WindowInsets.statusBars
    AnimatedVisibility(
        browser.notice != null, Modifier.align(Alignment.TopCenter).padding(top = with(LocalDensity.current) { top.getTop(this).toDp() } + 10.dp).zIndex(9f),
        enter = slideInVertically(bouncy()) { -it * 2 } + scaleIn(bouncy(), .7f), exit = slideOutVertically { -it * 2 } + fadeOut(),
    ) {
        val p = LocalPalette.current
        Text(last, Modifier.padding(horizontal = 20.dp).clip(RoundedCornerShape(22.dp)).background(if (p.dark) Color(0xF02A2340) else Color(0xF7FFFFFF)).border(1.dp, p.line, RoundedCornerShape(22.dp)).padding(18.dp, 12.dp), fontWeight = FontWeight.Medium)
    }
}

/** Pfeil, der bei der Zurück-Geste hinter der Seite hervorkommt. */
@Composable
private fun BoxScope.BackHint(pull: Float) {
    if (pull == 0f) return
    val t = (abs(pull) * 2.2f).coerceAtMost(1f)
    Box(
        Modifier.align(if (pull > 0) Alignment.CenterStart else Alignment.CenterEnd).padding(horizontal = 6.dp)
            .graphicsLayer { alpha = t; scaleX = .5f + .5f * t; scaleY = scaleX }
            .size(40.dp).clip(CircleShape).background(HotBrush),
        Alignment.Center,
    ) { Glyph(Ic.Back, null, tint = Color.White, size = 20.dp) }
}

/** Die Seite selbst: randlos, unter die Statusleiste weiterfließend und bis unter die Gestenleiste. */
@Composable
private fun PageArea(browser: Browser, tab: Tab) {
    val page = tab.page
    if (page == null || tab.url.isEmpty()) return StartPage(browser)
    val web = rememberBackdrop()
    val density = LocalDensity.current
    val insets = WindowInsets.statusBars
    val immersive = browser.flag("immersive", false)
    val top = if (immersive) 0f else insets.getTop(density).toFloat()
    val ime = if (browser.sheet == null) with(density) { WindowInsets.ime.getBottom(this).toDp() } else 0.dp
    Box(Modifier.fillMaxSize().flowUnderStatusBar(web, top, Color(tab.color))) {
        key(tab.id, page) {
            AndroidView(
                { (page.parent as? ViewGroup)?.removeView(page); page },
                Modifier.fillMaxSize().padding(top = with(density) { top.toDp() }, bottom = ime).capture(web),
                onRelease = {},
            )
        }
        val progress by animateFloatAsState(if (tab.loading) tab.progress.coerceAtLeast(.08f) else 1f, smooth(), label = "progress")
        val glow by animateFloatAsState(if (tab.loading) 1f else 0f, label = "glow")
        if (glow > 0f) Box(
            Modifier.fillMaxWidth().padding(top = with(density) { top.toDp() }).height(3.dp).graphicsLayer { alpha = glow }.drawBehind {
                drawRoundRect(HotBrush, size = Size(size.width * progress, size.height), cornerRadius = CornerRadius(size.height))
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

/**
 * Die schwebende Leiste. Antippen: Adresse. Seitlich wischen: Tab wechseln. Nach oben wischen:
 * Tab-Übersicht. Nach unten wischen: Leiste schrumpft zum Griff. Gedrückt halten und ziehen: Leiste nach oben oder unten versetzen.
 */
@Composable
private fun BoxScope.BottomBar(
    browser: Browser, backdrop: Backdrop, height: Float, show: (Sheet) -> Unit,
    onSwipeStart: () -> Unit, onSwipe: (Float) -> Unit, onSwipeEnd: (Float) -> Unit,
) {
    val p = LocalPalette.current
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val tab = browser.current
    val atTop = browser.flag("bar_top", false)
    val compact = browser.barCompact && tab.url.isNotEmpty() && !browser.finding
    val typing = WindowInsets.ime.getBottom(density) > 0 && !browser.finding
    val mini = browser.barMini && compact
    val wide = with(density) { LocalWindowInfo.current.containerSize.width.toDp() }
    val h by animateDpAsState(if (mini) 14.dp else if (compact) 38.dp else 60.dp, bouncy(), label = "h")
    val side by animateDpAsState(if (mini) (wide - 72.dp) / 2 else if (compact) wide / 4 else maxOf(14.dp, (wide - 560.dp) / 2), bouncy(), label = "side")
    val full by animateFloatAsState(if (compact) 0f else 1f, smooth(), label = "full")
    val move = remember { Animatable(0f) }
    var moving by remember { mutableStateOf(false) }
    val lift by animateFloatAsState(if (moving) 1.06f else 1f, bouncy(), label = "lift")
    val currentShow by rememberUpdatedState(show)
    val ime = WindowInsets.ime.getBottom(density)
    val nav = with(density) { WindowInsets.navigationBars.getBottom(this).toDp() }
    val status = with(density) { WindowInsets.statusBars.getTop(this).toDp() }

    Column(
        Modifier.align(if (atTop) Alignment.TopCenter else Alignment.BottomCenter).fillMaxWidth()
            .then(if (atTop) Modifier.padding(top = status + 8.dp) else Modifier.imePadding().padding(bottom = if (ime > 0) 10.dp else nav + 10.dp))
            .graphicsLayer { translationY = move.value; scaleX = lift; scaleY = lift },
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (!atTop) Chips(browser, backdrop)
        // Beim Tippen in der Seite gehört der Platz über der Tastatur der Seite.
        if (!typing) Row(
            Modifier.padding(horizontal = side.coerceAtLeast(0.dp)).fillMaxWidth().height(h)
                // Außen, damit Wischen und langes Drücken das Antippen zuerst abfangen können.
                .press(scaleTo = .97f) { if (compact) { browser.barCompact = false; browser.barMini = false } else if (!browser.finding) currentShow(Sheet.Search) }
                .glass(backdrop, 30.dp)
                .pointerInput(browser) {
                    var axis = 0
                    val tracker = androidx.compose.ui.input.pointer.util.VelocityTracker()
                    var up = 0f
                    detectDragGestures(
                        onDragStart = { axis = 0; up = 0f; tracker.resetTracking() },
                        onDragEnd = { if (axis == 1) onSwipeEnd(tracker.calculateVelocity().x) },
                        onDragCancel = { if (axis == 1) onSwipeEnd(0f) },
                    ) { change, drag ->
                        if (axis == 0) {
                            axis = if (abs(drag.x) > abs(drag.y)) 1 else 2
                            if (axis == 1) onSwipeStart()
                        }
                        tracker.addPosition(change.uptimeMillis, change.position)
                        change.consume()
                        if (axis == 1) onSwipe(drag.x) else if (axis == 2) {
                            up += if (browser.flag("bar_top", false)) drag.y else -drag.y
                            if (up > 34.dp.toPx()) {
                                axis = 3
                                haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                                currentShow(Sheet.Tabs)
                            } else if (up < -26.dp.toPx() && browser.current.url.isNotEmpty()) {
                                axis = 3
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
                            val top = browser.flag("bar_top", false)
                            val crossed = if (top) move.value > height * .3f else move.value < -height * .3f
                            scope.launch {
                                if (crossed) {
                                    // Anker wechseln, ohne dass die Leiste springt; der Rest federt ein.
                                    val travel = height - 60.dp.toPx() - (nav + status + 18.dp).toPx()
                                    move.snapTo(move.value + if (top) -travel else travel)
                                    browser.set("bar_top", !top)
                                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                }
                                move.animateTo(0f, bouncy())
                            }
                        },
                        onDragCancel = { moving = false; scope.launch { move.animateTo(0f, bouncy()) } },
                    ) { change, drag -> change.consume(); scope.launch { move.snapTo(move.value + drag.y) } }
                }
                .padding(horizontal = 6.dp),
            Arrangement.SpaceBetween, Alignment.CenterVertically,
        ) {
            if (mini) return@Row
            if (browser.finding) return@Row FindBar(browser)
            if (full > .05f) Box(Modifier.width(48.dp * full).graphicsLayer { alpha = full; scaleX = full; scaleY = full }, Alignment.Center) {
                Box(Modifier.size(44.dp).press(scaleTo = .8f) { currentShow(Sheet.Tabs) }, Alignment.Center) {
                    Box(Modifier.size(25.dp).border(1.8.dp, p.fg, RoundedCornerShape(8.dp)), Alignment.Center) {
                        AnimatedContent(browser.tabs.size, transitionSpec = {
                            val d = if (targetState > initialState) 1 else -1
                            (slideInVertically(bouncy()) { it * d } + fadeIn()) togetherWith (slideOutVertically { -it * d } + fadeOut())
                        }, label = "count") { Text(if (it > 99) "∞" else "$it", fontSize = 12.sp, fontWeight = FontWeight.Bold) }
                    }
                }
            }
            Row(Modifier.weight(1f), Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
                if (tab.url.isEmpty()) {
                    Glyph(Ic.Search, null, size = 18.dp, tint = p.dim)
                    Text("Suchen oder Adresse", color = p.dim, maxLines = 1)
                } else {
                    val on = remember(tab.url, browser.settings["shield_off"], browser.settings["adblock"]) { Native.activeOn(tab.url) }
                    Glyph(Ic.Shield, "Werbeblocker", size = 17.dp, tint = if (on) p.good else p.faint)
                    if (on && tab.blocked > 0 && !compact) Text("${tab.blocked}", color = p.good, fontSize = 12.5.sp, fontWeight = FontWeight.Bold)
                    Text((if (tab.url.startsWith("http:")) "⚠ " else "") + tab.host, fontWeight = FontWeight.SemiBold, fontSize = if (compact) 13.sp else 15.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
                }
            }
            if (full > .05f) Box(Modifier.width(48.dp * full).graphicsLayer { alpha = full; scaleX = full; scaleY = full }, Alignment.Center) {
                RoundButton(Ic.Menu, "Menü") { currentShow(Sheet.Menu) }
            }
        }
        if (atTop) Chips(browser, backdrop)
    }
}

@Composable
private fun FindBar(browser: Browser) = Row(Modifier.fillMaxWidth().fillMaxHeight(), verticalAlignment = Alignment.CenterVertically) {
    var text by remember { mutableStateOf("") }
    Field(text, { text = it; browser.find(it) }, "Auf der Seite suchen", Modifier.weight(1f).height(46.dp), Ic.Search)
    RoundButton(Ic.Back, "Vorheriger Treffer") { browser.current.page?.findNext(false) }
    RoundButton(Ic.Forward, "Nächster Treffer") { browser.current.page?.findNext(true) }
    RoundButton(Ic.Close, "Suche schließen") { browser.stopFind() }
}

/** Kurze Angebote direkt an der Leiste: anmelden oder Passwort speichern. */
@Composable
private fun Chips(browser: Browser, backdrop: Backdrop) {
    val tab = browser.current
    val origin = tab.loginOrigin
    var logins by remember { mutableStateOf<List<JSONObject>?>(null) }
    var locked by remember { mutableStateOf(false) }
    LaunchedEffect(origin, browser.vaultUnlocked) {
        logins = null
        locked = false
        if (origin == null) return@LaunchedEffect
        val state = Native.call("vault_state") as JSONObject
        if (state.getBoolean("unlocked")) logins = Native.list("vault_matches", "url" to origin) else locked = state.getBoolean("exists")
    }
    val offer = browser.offer
    val mode = when {
        offer != null -> 1
        origin != null && locked -> 2
        origin != null && !logins.isNullOrEmpty() -> 3
        else -> 0
    }
    AnimatedContent(mode, transitionSpec = { (scaleIn(bouncy(), .8f, TransformOrigin(.5f, 1f)) + fadeIn()) togetherWith (scaleOut(targetScale = .85f) + fadeOut()) }, label = "chips") { m ->
        if (m == 0) return@AnimatedContent Box(Modifier.fillMaxWidth())
        Row(Modifier.padding(horizontal = 14.dp, vertical = 8.dp).fillMaxWidth().glass(backdrop, 26.dp).padding(8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Glyph(Ic.Key, null, Modifier.padding(start = 8.dp), size = 20.dp)
            when (m) {
                1 -> if (offer != null) {
                    Column(Modifier.weight(1f)) {
                        Text(if (offer.kind == "update") "Passwort aktualisieren?" else "Passwort speichern?", fontWeight = FontWeight.SemiBold, maxLines = 1)
                        Text(offer.user.ifEmpty { hostOf(offer.url) }, color = LocalPalette.current.dim, fontSize = 12.sp, maxLines = 1)
                    }
                    RoundButton(Ic.Close, "Nicht speichern") { browser.offer = null }
                    GlassButton("Speichern", primary = true) { browser.saveOffer(offer) }
                }
                2 -> {
                    Text("Zum Anmelden entsperren", Modifier.weight(1f), maxLines = 1)
                    RoundButton(Ic.Close, "Schließen") { tab.loginOrigin = null }
                    GlassButton("Tresor", primary = true) { browser.sheet = Sheet.Vault }
                }
                3 -> {
                    logins.orEmpty().take(2).forEach { l -> GlassButton(l.getString("username").ifEmpty { "Anmelden" }, Modifier.weight(1f)) { browser.fill(l.getString("id")) } }
                    RoundButton(Ic.Close, "Schließen") { tab.loginOrigin = null }
                }
            }
        }
    }
}
