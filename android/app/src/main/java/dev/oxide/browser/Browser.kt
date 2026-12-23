package dev.oxide.browser

import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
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
import kotlinx.coroutines.CoroutineScope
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
    var thumb by mutableStateOf<ImageBitmap?>(null)
    var page by mutableStateOf<Page?>(null)
    var loginOrigin by mutableStateOf<String?>(null)
    var parent: Tab? = null
    var frozen: Bundle? = null
    var used = 0L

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

    val popupGuard get() = flag("popups", true)
    fun flag(key: String, default: Boolean) = settings[key] as? Boolean ?: default

    fun set(key: String, value: Any) {
        settings[key] = value
        scope.launch { Native.call("set", "key" to key, "value" to value) }
    }

    fun restore() {
        val saved = Native.now("settings") as JSONObject
        for (k in saved.keys()) settings[k] = saved.get(k)
        blockedTotal = saved.optLong("blocked_total")
        val session = saved.optJSONObject("session")
        if (flag("restore", true)) {
            session?.optJSONArray("tabs")?.objects()?.forEach { tabs += Tab(nextId++, it.optString("url"), it.optString("title")) }
        }
        if (tabs.isEmpty()) tabs += Tab(nextId++)
        select(tabs[(session?.optInt("active") ?: 0).coerceIn(tabs.indices)])
    }

    fun save() {
        val list = JSONArray(tabs.map { JSONObject().put("url", it.url).put("title", it.title) })
        val session = JSONObject().put("tabs", list).put("active", tabs.indexOf(current).coerceAtLeast(0))
        val total = blockedTotal
        scope.launch {
            Native.call("set", "key" to "session", "value" to session)
            Native.call("set", "key" to "blocked_total", "value" to total)
        }
    }

    // --- Tabs ---------------------------------------------------------------------------------

    fun select(tab: Tab) {
        if (current !== tab) current.page?.onPause()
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
        if (state == null || page.restoreState(state) == null) page.open(tab.url)
    }

    private fun freeze(tab: Tab) {
        val page = tab.page ?: return
        tab.frozen = Bundle().also { page.saveState(it) }
        drop(tab)
    }

    private fun drop(tab: Tab) {
        val page = tab.page ?: return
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

    fun openPopup(opener: Tab, source: String): Page {
        val tab = Tab(nextId++)
        tab.parent = opener
        val page = Page(activity, this, tab)
        page.popupOf = source
        tab.page = page
        tab.url = source
        tabs.add(tabs.indexOf(opener) + 1, tab)
        select(tab)
        return page
    }

    fun close(tab: Tab) {
        val i = tabs.indexOf(tab)
        if (i < 0) return
        tabs.removeAt(i)
        if (tabs.isEmpty()) tabs += Tab(nextId++)
        if (current === tab) select(tab.parent?.takeIf { it in tabs } ?: tabs[i.coerceAtMost(tabs.lastIndex)])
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
            tab.url.isNotEmpty() -> {
                drop(tab)
                tab.url = ""
                tab.title = ""
                tab.icon = null
                tab.canBack = false
                tab.loading = false
                save()
            }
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

    fun onCrash(tab: Tab) {
        drop(tab)
        if (tab === current) {
            toast("Die Seite ist abgestürzt und wird neu geladen")
            wake(tab)
        }
    }

    fun onPageScroll(tab: Tab, dy: Int, y: Int, atEnd: Boolean) {
        if (tab !== current) return
        // Kleine Zitterbewegungen ignorieren: erst nach ~40 dp in eine Richtung reagieren.
        scrolled = if (scrolled.toLong() * dy < 0) dy else scrolled + dy
        val limit = 40 * activity.resources.displayMetrics.density
        if (y <= 0 || scrolled < -limit) barCompact = false else if (scrolled > limit) barCompact = true
        if (atEnd) barMini = true else if (dy < 0 && scrolled < -limit / 2) barMini = false
    }

    fun onLoginForm(tab: Tab, origin: String) {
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

    fun fill(id: String) {
        val page = current.page ?: return
        runCatching { page.evaluateJavascript(Native.fillScript(id, page.url.orEmpty()), null) }.onFailure { toast(it.message ?: "Fehler") }
        current.loginOrigin = null
    }

    fun showFullscreen(view: View, callback: WebChromeClient.CustomViewCallback) {
        if (fullscreen != null) return callback.onCustomViewHidden()
        fullscreen = view
        fullscreenCallback = callback
        activity.setImmersive(true)
    }

    fun hideFullscreen() {
        if (fullscreen == null) return
        fullscreen = null
        fullscreenCallback?.onCustomViewHidden()
        fullscreenCallback = null
        activity.setImmersive(false)
    }

    fun destroy() = tabs.forEach(::drop)

    fun lockVault() {
        scope.launch {
            Native.call("vault_lock")
            vaultUnlocked = false
        }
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
