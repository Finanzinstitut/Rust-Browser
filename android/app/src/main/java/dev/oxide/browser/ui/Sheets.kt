package dev.oxide.browser.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterExitState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.oxide.browser.Browser
import dev.oxide.browser.Native
import dev.oxide.browser.Sheet
import dev.oxide.browser.Tab
import dev.oxide.browser.hostOf
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import kotlin.math.abs

/** Bereiche, die sich das Dock am unteren Rand teilen. */
private val DOCK = listOf(Sheet.History to Ic.Clock, Sheet.Bookmarks to Ic.Book, Sheet.Vault to Ic.Key, Sheet.Import to Ic.Import, Sheet.Settings to Ic.Gear)
private val Sheet.title
    get() = when (this) {
        Sheet.History -> "Verlauf"
        Sheet.Bookmarks -> "Lesezeichen"
        Sheet.Vault -> "Passwörter"
        Sheet.Import -> "Übernehmen"
        Sheet.Settings -> "Einstellungen"
        else -> ""
    }

@Composable
fun Sheets(browser: Browser) {
    val pull = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val sheet = browser.sheet
    PredictiveBackHandler(sheet != null) { progress ->
        try {
            progress.collect { pull.snapTo(it.progress) }
            // `pull` bleibt stehen: die Ebene verschwindet von dort aus, statt noch einmal groß zu werden.
            browser.sheet = null
        } catch (e: CancellationException) {
            scope.launch { pull.animateTo(0f, bouncy()) }
            throw e
        }
    }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(sheet) {
        if (sheet != Sheet.Vault) browser.afterUnlock = null
        // Beim Suchen auf der Seite öffnet sich die Tastatur gerade erst.
        if (sheet != null) pull.snapTo(0f) else if (!browser.finding) keyboard?.hide()
    }
    val kind = when (sheet) {
        null, Sheet.Search, Sheet.Menu, Sheet.Tabs -> sheet
        else -> Sheet.History
    }
    AnimatedContent(
        kind,
        Modifier.fillMaxSize().graphicsLayer {
            val t = pull.value
            scaleX = 1f - .12f * t
            scaleY = scaleX
            translationY = t * 40.dp.toPx()
            alpha = 1f - .35f * t
        },
        transitionSpec = {
            (when {
                targetState == Sheet.Tabs -> (fadeIn() + scaleIn(smooth(), 1.35f)) togetherWith fadeOut()
                initialState == Sheet.Tabs && targetState == null -> fadeIn() togetherWith (fadeOut() + scaleOut(smooth(), 1.25f))
                else -> (fadeIn() + slideInVertically(bouncy()) { it / 5 } + scaleIn(bouncy(), .9f, TransformOrigin(.5f, 1f))) togetherWith (fadeOut() + slideOutVertically(smooth(IntOffset.VisibilityThreshold)) { it / 6 })
            }).using(null)
        },
        label = "sheet",
    ) { k ->
        // Was gerade verschwindet, nimmt nichts mehr an – sonst öffnet doppeltes Tippen zwei Tabs.
        val leaving = transition.targetState != EnterExitState.Visible
        if (k != null) Box(Modifier.fillMaxSize().then(if (leaving) Modifier.inert() else Modifier).pointerInput(Unit) { detectTapGestures { browser.sheet = null } }) {
            when (k) {
                Sheet.Search -> SearchSheet(browser)
                Sheet.Menu -> MenuSheet(browser)
                Sheet.Tabs -> TabsSheet(browser)
                else -> DockSheet(browser)
            }
        }
    }
}

private fun Modifier.inert() = pointerInput(Unit) {
    awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() } }
}

/** Nimmt Berührungen an, damit sie nicht die Ebene darunter schließen. Kein `clickable`: das wäre für TalkBack ein Knopf. */
private fun Modifier.solid() = pointerInput(Unit) { detectTapGestures {} }

@Composable
private fun Modifier.card(radius: Dp) = LocalPalette.current.let { p ->
    val shape = RoundedCornerShape(radius)
    clip(shape).background(p.sheet).border(1.dp, Brush.verticalGradient(listOf(Color.White.copy(alpha = if (p.dark) .34f else .95f), p.line.copy(alpha = .08f))), shape)
}

/** Lässt sich nach unten wegziehen, überall wo kein Inhalt scrollt. */
@Composable
private fun DragDown(close: () -> Unit, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val y = rememberSlide()
    val far = with(LocalDensity.current) { 130.dp.toPx() }
    Column(
        Modifier.graphicsLayer { translationY = if (y.value > 0) y.value else y.value * .15f }
            .draggable(rememberDraggableState(y::by), Orientation.Vertical, onDragStopped = { v -> if (y.value + v * .15f > far) close() else y.glide(0f, v) })
            .then(modifier),
    ) {
        Box(Modifier.fillMaxWidth().padding(vertical = 10.dp), Alignment.Center) { Box(Modifier.size(40.dp, 5.dp).clip(CircleShape).background(LocalPalette.current.faint)) }
        content()
    }
}

// ---------- Suche ----------

private class Hint(val title: String, val url: String?, val tag: String, val run: () -> Unit) {
    val key = tag + (url ?: if (tag == "Öffnen") "" else title)
}

@Composable
private fun BoxScope.SearchSheet(browser: Browser) {
    val p = LocalPalette.current
    val focus = remember { FocusRequester() }
    val start = remember { browser.current.url }
    var text by remember { mutableStateOf(TextFieldValue(start, TextRange(0, start.length))) }
    var hints by remember { mutableStateOf(emptyList<Hint>()) }
    LaunchedEffect(Unit) { delay(60); focus.requestFocus() }
    LaunchedEffect(text.text) {
        val q = text.text.trim()
        if (q.isEmpty() || q == start) {
            hints = Native.list("top_sites", "limit" to 6).map { v -> v.getString("url").let { Hint(v.getString("title").ifEmpty { hostOf(it) }, it, "Häufig") { browser.go(it) } } }
            return@LaunchedEffect
        }
        delay(60)
        val open = browser.tabs.filter { it !== browser.current && it.url.isNotEmpty() && (it.title + it.url).contains(q, true) }.take(2)
            .map { Hint(it.label, it.url, "Offener Tab") { browser.sheet = null; browser.select(it) } }
        val pages = Native.list("suggest", "query" to q).map { v ->
            val url = v.getString("url")
            Hint(v.getString("title").ifEmpty { url }, url, if (v.getString("kind") == "bookmark") "Lesezeichen" else "Verlauf") { browser.go(url) }
        }
        // Zwei Tabs mit derselben Adresse wären doppelte Schlüssel, und daran stürzt die Liste ab.
        val base = (listOf(Hint(q, null, "Öffnen") { browser.search(q) }) + open + pages).distinctBy { it.key }
        hints = base
        val remote = runCatching { Native.call("suggest_remote", "query" to q) as JSONArray }.getOrNull() ?: return@LaunchedEffect
        hints = (base + List(remote.length()) { remote.getString(it) }.filter { it != q }.map { s -> Hint(s, null, "Suche") { browser.search(s) } }).distinctBy { it.key }.take(11)
    }
    Column(Modifier.align(Alignment.BottomCenter).widthIn(max = 640.dp).fillMaxWidth().statusBarsPadding().navigationBarsPadding().imePadding().padding(horizontal = 14.dp).padding(bottom = 10.dp, top = 20.dp)) {
        LazyColumn(Modifier.weight(1f, false).fillMaxWidth(), reverseLayout = true, contentPadding = PaddingValues(vertical = 10.dp)) {
            itemsIndexed(hints, key = { _, h -> h.key }) { i, h ->
                Item(
                    h.title, h.url, { if (h.url != null) Avatar(hostOf(h.url), 40.dp, 14.dp) else IconLead(Ic.Search) }, Modifier.animateItem().enter(i), h.run,
                ) { Text(h.tag, color = p.faint, fontSize = 11.5.sp) }
            }
        }
        Row(Modifier.fillMaxWidth().height(60.dp).solid().card(30.dp).padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Glyph(Ic.Search, null, tint = Hot[1])
            Box(Modifier.weight(1f)) {
                if (text.text.isEmpty()) Text("Suchen oder Adresse", Modifier.clearAndSetSemantics {}, color = p.dim)
                BasicTextField(
                    text, { text = it }, Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = "Suchen oder Adresse" }, singleLine = true,
                    textStyle = TextStyle(color = p.fg, fontSize = 17.sp), cursorBrush = SolidColor(Hot[0]),
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions { text.text.trim().takeIf { it.isNotEmpty() }?.let(browser::search) },
                )
            }
            Appear(text.text.isNotEmpty()) { RoundButton(Ic.Close, "Eingabe löschen") { text = TextFieldValue() } }
        }
    }
}

// ---------- Menü ----------

@Composable
private fun BoxScope.MenuSheet(browser: Browser) {
    val p = LocalPalette.current
    val scope = rememberCoroutineScope()
    // Festgehalten, damit das Menü beim Zuklappen nicht schon den neuen, leeren Tab beschreibt.
    val tab = remember { browser.current }
    val page = tab.page
    val onPage = remember { tab.url.isNotEmpty() }
    val scroll = rememberScrollState()
    var marked by remember { mutableStateOf(false) }
    var shield by remember { mutableStateOf(onPage && Native.activeOn(tab.url)) }
    LaunchedEffect(tab.url) { marked = Native.call("bookmarked", "url" to tab.url) as Boolean }
    val close = { browser.sheet = null }
    DragDown(close, Modifier.align(Alignment.BottomCenter).widthIn(max = 560.dp).statusBarsPadding().navigationBarsPadding().padding(12.dp).solid().card(34.dp).verticalScroll(scroll, scroll.maxValue > 0).padding(horizontal = 14.dp).padding(bottom = 14.dp)) {
        if (onPage) Row(Modifier.fillMaxWidth().pane(24.dp).padding(14.dp), Arrangement.spacedBy(13.dp), Alignment.CenterVertically) {
            Avatar(tab.host, 44.dp, 15.dp)
            Column(Modifier.weight(1f)) {
                Text(tab.host, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(if (shield) "${tab.blocked} Anfragen blockiert" else "Werbeblocker hier aus", color = if (shield) p.good else p.dim, fontSize = 13.sp)
            }
            Glyph(Ic.Shield, null, tint = if (shield) p.good else p.faint)
            Toggle(shield, "Werbeblocker auf dieser Seite") { on ->
                shield = on
                scope.launch {
                    Native.call("shield_site", "url" to tab.url, "on" to on)
                    browser.settings["shield_off"] = (Native.call("settings") as org.json.JSONObject).opt("shield_off")?.toString()
                    page?.resetFilters()
                }
            }
        }
        val actions = buildList<Triple<Ic, String, () -> Unit>> {
            add(Triple(Ic.Plus, "Neuer Tab") { browser.sheet = null; browser.newTab() })
            if (onPage) {
                add(Triple(Ic.Reload, if (tab.loading) "Anhalten" else "Neu laden") { close(); if (tab.loading) page?.stopLoading() else page?.reload() })
                add(Triple(Ic.Forward, "Vorwärts") { close(); page?.goForward() })
                add(Triple(if (marked) Ic.StarOn else Ic.Star, if (marked) "Gemerkt" else "Merken") { scope.launch { marked = Native.call("bookmark_toggle", "url" to tab.url, "title" to tab.title) as Boolean } })
                add(Triple(Ic.Share, "Teilen") { close(); browser.activity.share(tab.url) })
                add(Triple(Ic.Search, "Suchen") { close(); browser.finding = true })
                add(Triple(Ic.Desktop, if (page?.desktop == true) "Mobil" else "Desktop") { close(); page?.requestDesktop(!page.desktop) })
            }
        }
        actions.chunked(4).forEachIndexed { r, row ->
            Row(Modifier.fillMaxWidth().padding(top = 12.dp)) {
                row.forEachIndexed { i, (icon, label, run) ->
                    val on = !(icon == Ic.Forward && !tab.canForward)
                    Column(Modifier.weight(1f).enter(r * 4 + i).graphicsLayer { alpha = if (on) 1f else .35f }.press(on, .85f, onClick = run), Arrangement.spacedBy(7.dp), Alignment.CenterHorizontally) {
                        Box(Modifier.size(54.dp).pane(19.dp), Alignment.Center) { Glyph(icon, null, tint = if (icon == Ic.StarOn) Hot[0] else p.fg) }
                        Text(label, fontSize = 12.sp, color = p.dim, maxLines = 1)
                    }
                }
                repeat(4 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        Spacer(Modifier.height(16.dp))
        Dock(null) { browser.sheet = it }
    }
}

// ---------- Tab-Übersicht ----------

@Composable
private fun BoxScope.TabsSheet(browser: Browser) {
    val grid = rememberLazyGridState(browser.tabs.indexOf(browser.current).coerceAtLeast(0))
    LazyVerticalGrid(
        GridCells.Adaptive(150.dp), Modifier.fillMaxSize(), grid, PaddingValues(16.dp, 64.dp, 16.dp, 150.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp), horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        items(browser.tabs, key = { it.id }) { tab ->
            TabCard(tab, tab === browser.current, Modifier.animateItem(placementSpec = bouncy()), { browser.sheet = null; browser.select(tab) }) { browser.close(tab) }
        }
    }
    Row(
        Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 16.dp).solid().card(34.dp).padding(8.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        ConfirmButton("Alle schließen") { browser.closeAll(); browser.sheet = null }
        Box(Modifier.size(56.dp).press(scaleTo = .82f) { browser.newTab(); browser.sheet = null }.clip(CircleShape).background(HotBrush), Alignment.Center) { Glyph(Ic.Plus, "Neuer Tab", tint = Color.White) }
        GlassButton("Fertig") { browser.sheet = null }
    }
}

@Composable
private fun TabCard(tab: Tab, active: Boolean, modifier: Modifier, open: () -> Unit, close: () -> Unit) {
    val p = LocalPalette.current
    val x = rememberSlide()
    val haptic = LocalHapticFeedback.current
    BoxWithConstraints(modifier) {
        val width = constraints.maxWidth.toFloat()
        val shape = RoundedCornerShape(24.dp)
        fun leave(to: Float, velocity: Float = 0f) {
            haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
            x.glide(to, velocity, smooth(1f), close)
        }
        Column(
            Modifier.graphicsLayer {
                translationX = x.value
                rotationZ = x.value / width * 9f
                alpha = 1f - (abs(x.value) / width / 1.3f).coerceIn(0f, 1f)
            }.draggable(rememberDraggableState(x::by), Orientation.Horizontal, onDragStopped = { v ->
                val end = x.value + v * .2f
                if (abs(end) > width * .45f) leave(if (end > 0) width * 1.4f else -width * 1.4f, v) else x.glide(0f, v)
            }).press(scaleTo = .95f, onClick = open).clip(shape).background(p.sheet)
                .then(if (active) Modifier.border(2.dp, HotBrush, shape) else Modifier.border(1.dp, p.fg.copy(alpha = .14f), shape)),
        ) {
            Row(Modifier.padding(start = 10.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                val icon = tab.icon
                if (icon != null) Image(icon.asImageBitmap(), null, Modifier.size(20.dp).clip(RoundedCornerShape(6.dp))) else Avatar(tab.host.ifEmpty { "Oxide" }, 20.dp, 7.dp)
                Text(tab.label, Modifier.weight(1f), fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Medium)
                RoundButton(Ic.Close, "Tab schließen", size = 40.dp, tint = p.dim) { leave(-width * 1.4f) }
            }
            Box(Modifier.fillMaxWidth().height(200.dp).background(if (tab.url.isEmpty()) p.ink else Color(tab.color)), Alignment.Center) {
                val thumb = tab.thumb
                if (thumb != null) Image(thumb, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter) else Avatar(tab.host.ifEmpty { "Oxide" }, 52.dp, 18.dp)
            }
        }
    }
}

// ---------- Dock ----------

@Composable
private fun Dock(active: Sheet?, modifier: Modifier = Modifier, pick: (Sheet) -> Unit) = BoxWithConstraints(modifier.fillMaxWidth().height(58.dp).pane(26.dp)) {
    val p = LocalPalette.current
    val cell = maxWidth / DOCK.size
    val index = DOCK.indexOfFirst { it.first == active }
    val x by animateDpAsState(cell * index.coerceAtLeast(0), bouncy(), label = "dock")
    if (index >= 0) Box(Modifier.offset(x = x).width(cell).height(58.dp).padding(6.dp).clip(RoundedCornerShape(21.dp)).background(HotBrush))
    Row(Modifier.fillMaxSize()) {
        DOCK.forEach { (sheet, icon) ->
            Box(Modifier.weight(1f).height(58.dp).semantics { selected = sheet == active }.press(scaleTo = .8f) { pick(sheet) }, Alignment.Center) { Glyph(icon, sheet.title, tint = if (sheet == active) Color.White else p.dim) }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BoxScope.DockSheet(browser: Browser) {
    var last by remember { mutableStateOf(browser.sheet ?: Sheet.History) }
    browser.sheet?.let { s -> if (DOCK.any { it.first == s }) last = s }
    DragDown(
        { browser.sheet = null },
        Modifier.align(Alignment.BottomCenter).widthIn(max = 640.dp).fillMaxSize().systemBarsPadding().imePadding().padding(10.dp).solid().card(34.dp).padding(horizontal = 14.dp).padding(bottom = 14.dp),
    ) {
        AnimatedContent(last, Modifier.weight(1f), transitionSpec = {
            val d = if (targetState > initialState) 1 else -1
            (slideInHorizontally(smooth()) { it / 3 * d } + fadeIn()) togetherWith (slideOutHorizontally(smooth()) { -it / 3 * d } + fadeOut())
        }, label = "page") { s ->
            Column(Modifier.fillMaxSize()) {
                when (s) {
                    Sheet.History -> HistoryView(browser)
                    Sheet.Bookmarks -> BookmarksView(browser)
                    Sheet.Vault -> VaultView(browser)
                    Sheet.Import -> ImportView(browser)
                    else -> SettingsView(browser)
                }
            }
        }
        // Über der Tastatur gehört der knappe Platz dem Inhalt.
        AnimatedVisibility(!WindowInsets.isImeVisible) { Dock(last, Modifier.padding(top = 10.dp)) { browser.sheet = it } }
    }
}

@Composable
fun Title(text: String, trail: @Composable RowScope.() -> Unit = {}) = Row(Modifier.fillMaxWidth().height(56.dp).padding(start = 6.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
    Text(text, Modifier.weight(1f), fontSize = 25.sp, fontWeight = FontWeight.Bold, letterSpacing = (-.5).sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    trail()
}

/** Rückfrage einer Webseite nach Kamera, Mikrofon oder Standort. */
@Composable
fun BoxScope.Question(browser: Browser) {
    val ask = browser.activity.ask
    var last by remember { mutableStateOf(ask) }
    if (ask != null) last = ask
    BackHandler(ask != null) { ask?.answer?.invoke(false) }
    AnimatedVisibility(ask != null, Modifier.align(Alignment.BottomCenter), enter = slideInVertically(bouncy()) { it } + fadeIn(), exit = slideOutVertically { it } + fadeOut()) {
        val a = last ?: return@AnimatedVisibility
        val p = LocalPalette.current
        // Während des Ausblendens nicht noch einmal antworten: WebView wirft dann eine Ausnahme.
        fun answer(yes: Boolean) { if (browser.activity.ask === a) a.answer(yes) }
        Column(
            Modifier.navigationBarsPadding().imePadding().padding(14.dp).widthIn(max = 520.dp).fillMaxWidth().solid().clip(RoundedCornerShape(30.dp)).background(if (p.dark) Color(0xF52A2340) else Color(0xFAFFFFFF))
                .border(1.dp, p.fg.copy(alpha = .14f), RoundedCornerShape(30.dp)).padding(20.dp),
            Arrangement.spacedBy(16.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(13.dp), verticalAlignment = Alignment.CenterVertically) {
                Avatar(a.site, 44.dp, 15.dp)
                Column { Text("${a.site} möchte", fontWeight = FontWeight.SemiBold); Text(a.what, color = p.dim) }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton("Ablehnen", Modifier.weight(1f)) { answer(false) }
                GlassButton("Erlauben", Modifier.weight(1f), primary = true) { answer(true) }
            }
        }
    }
}
