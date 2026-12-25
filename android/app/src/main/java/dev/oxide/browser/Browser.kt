package dev.oxide.browser

import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.WebChromeClient
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.lifecycle.Lifecycle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

/** So viele Webviews bleiben gleichzeitig am Leben; ältere Tabs werden eingefroren. */
private const val MAX_LIVE = 6

class Tab(val id: Long, url: String = "", title: String = "") {
    var url by mutableStateOf(url)
    var title by mutableStateOf(title)
    var icon by mutableStateOf<Bitmap?>(null)
    var loading by mutableStateOf(false)
    var progress by mutableFloatStateOf(0f)
    var canBack by mutableStateOf(false)
    var canForward by mutableStateOf(false)
    var blocked by mutableIntStateOf(0)
    var color by mutableIntStateOf(0xFFFFFFFF.toInt())
    /** Oberste sichtbare Pixelzeile der Seite; sie läuft unter der Statusleiste weiter. */
    var edge by mutableStateOf<ImageBitmap?>(null)
    /** Ob diese Zeile hell ist; `null`, solange sie fehlt. */
    var edgeLight by mutableStateOf<Boolean?>(null)
    /** Zählt Scrollbewegungen, damit [edge] mitwandert. */
    var moved by mutableIntStateOf(0)
    var thumb by mutableStateOf<ImageBitmap?>(null)
    var page by mutableStateOf<Page?>(null)
    var loginOrigin by mutableStateOf<String?>(null)
    /** Zählt gemeldete Login-Formulare; mehrstufige Anmeldungen melden sich auf derselben Seite mehrmals. */
    var loginForms by mutableIntStateOf(0)
    var loginFilled = false
    /** Zuletzt eingesetztes Login; gilt auch, wenn das Passwort erst im zweiten Schritt dran ist. */
    var loginUsed: String? = null
    var parent: Tab? = null
    var frozen: Bundle? = null
    var used = 0L
    var crashed = 0L

    val host get() = hostOf(url)
    val label get() = title.ifEmpty { host.ifEmpty { "Neuer Tab" } }
}

fun hostOf(url: String): String = Uri.parse(url).host?.removePrefix("www.") ?: ""

/** Welche Ebene über der Seite liegt. */
enum class Sheet { Search, Menu, Tabs, History, Bookmarks, Vault, Import, Settings }

/** Ein gerade abgeschicktes Login, das zum Speichern angeboten wird. */
class Offer(val url: String, val user: String, val password: String, val kind: String)

class Browser(val activity: MainActivity, private val scope: CoroutineScope) {
    val tabs = mutableStateListOf<Tab>()
    var current by mutableStateOf(Tab(0))
        private set
    var sheet by mutableStateOf<Sheet?>(null)
    var offer by mutableStateOf<Offer?>(null)
    var notice by mutableStateOf<String?>(null)
    var fullscreen by mutableStateOf<View?>(null)
        private set
    var finding by mutableStateOf(false)
    /** Leiste beim Lesen klein, beim Hochscrollen groß. */
    var barCompact by mutableStateOf(false)
    var blockedTotal by mutableLongStateOf(0)
        private set
    /** Ganz klein: am Seitenende oder nach Wischen nach unten. */
    var barMini by mutableStateOf(false)
    var vaultUnlocked by mutableStateOf(false)
    var importing by mutableStateOf(false)
    /** Importierte Passwortdatei, die noch unverschlüsselt herumliegt. */
    var leftover by mutableStateOf<Uri?>(null)
    /** Was nach dem Entsperren des Tresors weitergehen soll. */
    var afterUnlock: (() -> Unit)? = null
    val settings = mutableStateMapOf<String, Any?>()

    private var fullscreenCallback: WebChromeClient.CustomViewCallback? = null
    private var nextId = 1L
    private var clock = 0L
    private var noticeJob: Job? = null
    private var scrolled = 0

    /** Pop-ups, die noch nichts Vorzeigbares geladen haben. */
    private val waiting = mutableSetOf<Tab>()

    @Volatile
    private var session = JSONObject()

    val popupGuard get() = flag("popups", true)
    fun flag(key: String, default: Boolean) = settings[key] as? Boolean ?: default

    fun set(key: String, value: Any) {
        settings[key] = value
        scope.launch {
            Native.call("set", "key" to key, "value" to value)
            if (key == "adblock") tabs.forEach { it.page?.resetFilters() }
        }
    }

    /** Mit [fresh] bleiben die Tabs erhalten, gezeigt wird aber eine leere Startseite. */
    fun restore(fresh: Boolean = false) {
        val saved = Native.now("settings") as JSONObject
        for (k in saved.keys()) settings[k] = saved.get(k)
        blockedTotal = saved.optLong("blocked_total")
        val session = saved.optJSONObject("session")
        if (flag("restore", true)) {
            session?.optJSONArray("tabs")?.objects()?.forEach { tabs += Tab(nextId++, it.optString("url"), it.optString("title")) }
        }
        if (tabs.isEmpty() || fresh && tabs.none { it.url.isEmpty() }) tabs += Tab(nextId++)
        if (fresh) return select(tabs.first { it.url.isEmpty() })
        select(tabs[(session?.optInt("active") ?: 0).coerceIn(tabs.indices)])
    }

    /** Mit [now] auf der Stelle: Beim Verlassen der App kann der Prozess gleich darauf enden. */
    fun save(now: Boolean = false) {
        val list = JSONArray(tabs.map { JSONObject().put("url", it.url).put("title", it.title) })
        session = JSONObject().put("tabs", list).put("active", tabs.indexOf(current).coerceAtLeast(0))
        if (now) write() else scope.launch(Dispatchers.IO) { write() }
    }

    /** Schreibt immer den neuesten Stand, egal in welcher Reihenfolge wartende Aufrufe drankommen. */
    @Synchronized
    private fun write() {
        runCatching {
            Native.now("set", "key" to "session", "value" to session)
            Native.now("set", "key" to "blocked_total", "value" to blockedTotal)
        }
    }

    /** Hält alle Seiten an, auch die Zeitgeber der Hintergrund-Tabs. */
    fun pause() {
        tabs.firstNotNullOfOrNull { it.page }?.pauseTimers()
        current.page?.onPause()
    }

    fun resume() {
        tabs.firstNotNullOfOrNull { it.page }?.resumeTimers()
        if (current.url.isNotEmpty()) wake(current)
        current.page?.onResume()
    }

    // --- Tabs ---------------------------------------------------------------------------------

    fun select(tab: Tab) {
        if (current !== tab) {
            current.page?.onPause()
            hideFullscreen()
            activity.cancelAsk()
        }
        current = tab
        tab.used = ++clock
        barCompact = false
        barMini = false
        finding = false
        offer = null
        if (tab.url.isNotEmpty()) wake(tab)
        tab.page?.onResume()
        tabs.filter { it.page != null && it !== tab }.sortedByDescending { it.used }.drop(MAX_LIVE - 1).forEach(::freeze)
    }

    private fun wake(tab: Tab) {
        if (tab.page != null) return
        val page = Page(activity, this, tab)
        tab.page = page
        val state = tab.frozen
        tab.frozen = null
        if (state == null || !page.thaw(state, tab.url)) page.open(tab.url)
    }

    private fun freeze(tab: Tab) {
        val page = tab.page ?: return
        tab.frozen = Bundle().also { page.saveState(it) }
        drop(tab)
    }

    private fun drop(tab: Tab) {
        val page = tab.page ?: return
        if (tab === current) hideFullscreen()
        tab.page = null
        (page.parent as? ViewGroup)?.removeView(page)
        page.stopLoading()
        page.destroy()
    }

    fun newTab(url: String = "", parent: Tab? = null): Tab {
        val tab = Tab(nextId++, url)
        tab.parent = parent
        tabs.add(if (parent != null) tabs.indexOf(parent) + 1 else tabs.size, tab)
        select(tab)
        save()
        return tab
    }

    /**
     * Bereitet ein Pop-up vor, ohne es gleich zu zeigen: Führt es zu Werbung, verschwindet es, ohne dass
     * der Nutzer etwas davon sieht.
     */
    fun openPopup(opener: Tab, source: String): Page {
        val tab = Tab(nextId++, source)
        tab.parent = opener
        val page = Page(activity, this, tab, source)
        tab.page = page
        waiting += tab
        scope.launch {
            delay(800)
            reveal(tab)
        }
        return page
    }

    fun reveal(tab: Tab) {
        if (!waiting.remove(tab)) return
        val i = tabs.indexOf(tab.parent)
        tabs.add(if (i < 0) tabs.size else i + 1, tab)
        select(tab)
    }

    /** Eine Navigation ist verpufft (gesperrt, Download, andere App): Adresse zurücksetzen, leere Tabs aufräumen. */
    fun abandon(tab: Tab) {
        val page = tab.page ?: return
        val url = page.committed
        page.settle()
        tab.loading = false
        when {
            url != null -> tab.url = url
            tab in waiting || tab.parent in tabs -> close(tab)
            else -> clear(tab)
        }
    }

    /** Zurück zur Startseite. */
    private fun clear(tab: Tab) {
        drop(tab)
        tab.url = ""
        tab.title = ""
        tab.icon = null
        tab.canBack = false
        tab.canForward = false
        tab.loading = false
        tab.loginOrigin = null
        save()
    }

    fun close(tab: Tab) {
        waiting -= tab
        val i = tabs.indexOf(tab)
        if (i < 0) return drop(tab)
        tabs.removeAt(i)
        if (tabs.isEmpty()) tabs += Tab(nextId++)
        if (current === tab) select(tab.parent?.takeIf { it in tabs } ?: tabs[i.coerceAtMost(tabs.lastIndex)])
        // Sonst hielten Kinder geschlossene Tabs samt Vorschaubild im Speicher.
        tabs.forEach { if (it.parent === tab) it.parent = tab.parent }
        drop(tab)
        save()
    }

    fun closeAll() {
        val old = tabs.toList()
        tabs.clear()
        tabs += Tab(nextId++)
        select(tabs[0])
        old.forEach(::drop)
        save()
    }

    // --- Navigation ----------------------------------------------------------------------------

    fun go(url: String) {
        val tab = current
        tab.url = url
        tab.loading = true
        tab.progress = 0.05f
        sheet = null
        val fresh = tab.page == null
        wake(tab)
        if (!fresh) tab.page?.open(url)
        tab.page?.onResume()
    }

    fun search(input: String) = go(Native.now("resolve", "input" to input) as String)

    /** Ob „Zurück“ innerhalb der App noch etwas bewirkt; sonst übernimmt das System (Startbildschirm). */
    val canGoBack get() = fullscreen != null || sheet != null || finding || current.canBack || current.parent in tabs || current.url.isNotEmpty()

    fun back() {
        val tab = current
        when {
            fullscreen != null -> hideFullscreen()
            sheet != null -> sheet = null
            finding -> stopFind()
            tab.page?.canGoBack() == true -> tab.page?.goBack()
            tab.parent in tabs -> close(tab)
            tab.url.isNotEmpty() -> clear(tab)
        }
    }

    fun find(text: String) {
        finding = true
        current.page?.findAllAsync(text)
    }

    fun stopFind() {
        finding = false
        current.page?.clearMatches()
    }

    // --- Rückmeldungen der Seite ---------------------------------------------------------------------

    fun onBlocked(tab: Tab) {
        tab.blocked++
        blockedTotal++
    }

    fun onTitle(tab: Tab) {
        scope.launch { Native.call("title", "url" to tab.url, "title" to tab.title) }
    }

    fun onLoaded(tab: Tab) {
        val (url, title) = tab.url to tab.title
        scope.launch { Native.call("visit", "url" to url, "title" to title) }
        save()
    }

    /** Alle Tabs teilen sich einen Prozess. [crashed] ist falsch, wenn Android ihn aus Speichernot beendet hat. */
    fun onCrash(tab: Tab, crashed: Boolean) {
        waiting -= tab
        drop(tab)
        // Im Hintergrund erst bei der Rückkehr neu laden, siehe [resume].
        if (tab !== current || !activity.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) return
        val now = SystemClock.elapsedRealtime()
        if (crashed && tab.crashed > 0 && now - tab.crashed < 15_000) {
            toast("Die Seite stürzt immer wieder ab")
            return clear(tab)
        }
        tab.crashed = now
        if (crashed) toast("Die Seite ist abgestürzt und wird neu geladen")
        wake(tab)
    }

    fun onPageScroll(tab: Tab, dy: Int, y: Int, atEnd: Boolean) {
        tab.moved++
        if (tab !== current) return
        // Kleine Zitterbewegungen ignorieren: erst nach ~40 dp in eine Richtung reagieren.
        scrolled = if (scrolled.toLong() * dy < 0) dy else scrolled + dy
        val limit = 40 * activity.resources.displayMetrics.density
        if (y <= 0 || scrolled < -limit) barCompact = false else if (scrolled > limit) barCompact = true
        if (atEnd) barMini = true else if (dy < 0 && scrolled < -limit / 2) barMini = false
    }

    fun onLoginForm(tab: Tab, origin: String) {
        tab.loginFilled = false
        tab.loginForms++
        tab.loginOrigin = origin
    }

    fun onLoginSubmit(tab: Tab, origin: String, user: String, password: String) {
        if (tab !== current) return
        scope.launch {
            val kind = Native.call("vault_should_save", "url" to origin, "username" to user, "password" to password) as? String
            if (kind != null) offer = Offer(origin, user, password, kind)
        }
    }

    /** Der Tresor ist offen: ein wartendes Vorhaben fortsetzen. */
    fun onUnlocked() {
        vaultUnlocked = true
        afterUnlock?.let {
            afterUnlock = null
            sheet = null
            it()
        }
    }

    fun saveOffer(o: Offer) {
        scope.launch {
            try {
                Native.call("vault_store", "url" to o.url, "username" to o.user, "password" to o.password)
                offer = null
                toast("Passwort gespeichert")
            } catch (e: CoreError) {
                if (e.code != "vault_locked") return@launch toast(e.message ?: "Fehler")
                afterUnlock = { saveOffer(o) }
                sheet = Sheet.Vault
            }
        }
    }

    /** Setzt ein Login ein; mit [auto] ungefragt und nur in leere Felder auf genau der gespeicherten Seite. */
    fun fill(id: String, auto: Boolean = false) {
        val page = current.page ?: return
        val url = page.committed ?: return
        // Das Skript läuft zeitversetzt; inzwischen könnte eine andere Seite geladen sein.
        val here = "location.protocol===${JSONObject.quote(Uri.parse(url).scheme + ":")}&&location.hostname===${JSONObject.quote(Uri.parse(url).host)}"
        runCatching { page.evaluateJavascript("if($here){${Native.fillScript(id, url, auto)}}", null) }.onFailure { if (!auto) toast(it.message ?: "Fehler") }
        current.loginUsed = id
        current.loginFilled = true
        if (!auto) current.loginOrigin = null
    }

    fun showFullscreen(view: View, callback: WebChromeClient.CustomViewCallback) {
        if (fullscreen != null) return callback.onCustomViewHidden()
        fullscreen = view
        fullscreenCallback = callback
        activity.videoMode(true)
    }

    fun hideFullscreen() {
        if (fullscreen == null) return
        fullscreen = null
        fullscreenCallback?.onCustomViewHidden()
        fullscreenCallback = null
        activity.videoMode(false)
    }

    fun destroy() = (tabs + waiting).forEach(::drop)

    /** Erst sperren, dann melden: Die Oberfläche fragt auf die Meldung hin den Kern nach dem Zustand. */
    fun lockVault() {
        Native.now("vault_lock")
        vaultUnlocked = false
        offer = null
    }

    fun toast(text: String) {
        noticeJob?.cancel()
        notice = text
        noticeJob = scope.launch {
            delay(2800)
            notice = null
        }
    }
}
