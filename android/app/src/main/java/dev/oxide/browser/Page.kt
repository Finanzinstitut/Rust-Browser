package dev.oxide.browser

import android.annotation.SuppressLint
import android.app.DownloadManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.net.http.SslError
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.MotionEvent
import android.view.View
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ServiceWorkerClient
import android.webkit.ServiceWorkerController
import android.webkit.SslErrorHandler
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ScriptHandler
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.security.SecureRandom
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

private val main = Handler(Looper.getMainLooper())
private val blocked get() = WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

private fun WebResourceRequest.header(name: String) = requestHeaders.orEmpty().entries.firstOrNull { it.key.equals(name, true) }?.value.orEmpty()

/** Nur Navigationen verlangen XHTML; `text/html` allein schicken auch XHR-Anfragen. */
private val WebResourceRequest.wantsPage get() = "application/xhtml+xml" in header("Accept")

/** Fragt den Rust-Kern und übersetzt die Entscheidung; `null` = normal laden. */
private fun filter(request: WebResourceRequest, page: String): WebResourceResponse? {
    val url = request.url.toString()
    if (!url.startsWith("http")) return null
    val referer = request.header("Referer")
    val verdict = Native.check(url, page.ifEmpty { referer }, referer, request.header("Accept"), request.header("Sec-Fetch-Dest"), request.method ?: "GET") ?: return null
    return when (verdict[0].toInt()) {
        0 -> blocked
        2 -> {
            val end = (1 until verdict.size).first { verdict[it] == 0.toByte() }
            WebResourceResponse(
                String(verdict, 1, end - 1), "utf-8", 200, "OK", mapOf("Access-Control-Allow-Origin" to "*"),
                ByteArrayInputStream(verdict, end + 1, verdict.size - end - 1),
            )
        }
        else -> null // WebView erlaubt keine Umleitung von Unteranfragen.
    }
}

fun setupServiceWorkers() {
    ServiceWorkerController.getInstance().setServiceWorkerClient(object : ServiceWorkerClient() {
        // Dokumente, die ein Service Worker nachlädt, hat die Seite selbst schon angefragt (und geprüft).
        override fun shouldInterceptRequest(request: WebResourceRequest) = if (request.wantsPage) null else filter(request, "")
    })
}

/** Ob [url], von [source] aus geöffnet, laut Filterlisten Werbung ist; [kind] ist `popup` oder `navigation`. */
private fun isAd(url: String, source: String, kind: String) = Native.check(url, source, source, "", kind, "GET")?.get(0) == 0.toByte()

/** Adresse ohne Tracking-Parameter oder `null`, wenn es nichts zu entfernen gibt. */
private fun strip(url: String) = Native.check(url, url, "", "", "document", "GET")?.takeIf { it[0] == 1.toByte() }?.let { String(it, 1, it.size - 1) }

/** So viele Hosts behalten je Tab ihr Filterskript; jedes davon wird in jedem Frame eingelesen. */
private const val MAX_SCRIPTS = 12

/** Eine Webview samt Filterung. Alles Sichtbare landet im zugehörigen [Tab]. */
@SuppressLint("SetJavaScriptEnabled", "ViewConstructor", "RequiresFeature")
class Page(context: Context, private val browser: Browser, private val tab: Tab, opener: String? = null) : WebView(context) {
    /** Adresse des obersten (auch erst ladenden) Dokuments; wird auch von Netzwerk-Threads gelesen. */
    @Volatile
    private var top = ""

    /** Host → Filterskript, das WebView vor jedem Seitenskript ausführt. */
    private val scripts = Collections.synchronizedMap(object : LinkedHashMap<String, ScriptHandler?>() {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, ScriptHandler?>) = (size > MAX_SCRIPTS).also { if (it) eldest.value?.remove() }
    })
    private val bridge = "ox" + SecureRandom().nextLong().toULong().toString(36)
    private val messages = WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
    private val atStart = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)

    /** Öffner-Adresse, solange der Nutzer ein Pop-up nicht berührt hat: Bis dahin darf es zu keiner Werbung führen. */
    @Volatile
    private var popupOf = opener

    /** Zuletzt wirklich geladene Adresse; `getUrl()` nennt auch schon laufende Navigationen. */
    var committed: String? = null
        private set

    /** Vom Nutzer gewollte Navigation (eingetippt, echter Link): Ihre Umleitungen gelten nicht als Werbung. */
    private var wanted = false
    private var opening: String? = null
    private var gone = false
    private var dialogs = 0
    private val recolor = Runnable(::readColor)
    private val mobileAgent: String
    var desktop = false
        private set

    init {
        setBackgroundColor(0xFFFFFFFF.toInt())
        isVerticalScrollBarEnabled = true
        overScrollMode = OVER_SCROLL_IF_CONTENT_SCROLLS
        // Der Zustand gilt für alle Webviews gemeinsam und könnte noch angehalten sein, siehe [Browser.pause].
        resumeTimers()
        settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            useWideViewPort = true
            loadWithOverviewMode = true
            builtInZoomControls = true
            displayZoomControls = false
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            mediaPlaybackRequiresUserGesture = true
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(true)
            safeBrowsingEnabled = true
            // Viele Anmeldeseiten sperren eingebettete Webviews aus; dies hier ist ein vollwertiger Browser.
            userAgentString = userAgentString.replace("; wv", "").replace(Regex("Version/[\\d.]+ "), "")
        }
        mobileAgent = settings.userAgentString
        clientHints()
        CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
        webViewClient = Client()
        webChromeClient = Chrome()
        setDownloadListener { url, agent, disposition, mime, _ -> download(url, agent, disposition, mime) }
        // Sonst erfährt jede Website den Paketnamen der App.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.REQUESTED_WITH_HEADER_ALLOW_LIST)) {
            WebSettingsCompat.setRequestedWithHeaderOriginAllowList(settings, emptySet())
        }
        if (opener == null) hook()
    }

    /**
     * Verbindet Seite und App. Ein Pop-up übernimmt beim Verknüpfen den Inhalt eines neuen Fensters und
     * verliert dabei alles vorher Angemeldete, deshalb geschieht das dort erst danach.
     */
    fun hook() {
        if (!messages || gone) return
        WebViewCompat.addWebMessageListener(this, bridge, setOf("*")) { _, message, origin, isMain, reply ->
            val m = runCatching { JSONObject(message.data ?: "") }.getOrNull() ?: return@addWebMessageListener
            when (m.optString("t")) {
                "css" -> {
                    val css = Native.genericCss(JSONArray(listOf(m.optJSONArray("c"), m.optJSONArray("i"), m.optJSONArray("x"))).toString())
                    if (css.isNotEmpty()) reply.postMessage(css)
                }
                "host" -> if (Native.activeOn(top)) {
                    val url = "$origin/"
                    val script = Native.pageScript(url)
                    register(url, script)
                    if (script.isNotEmpty()) reply.postMessage(guard(url, script))
                }
                // Nur das oberste Dokument darf den Tresor ansprechen; `origin` stammt von WebView, nicht von der Seite.
                "login" -> if (isMain) browser.onLoginForm(tab, origin.toString())
                "field" -> if (isMain && !tab.loginFilled) tab.loginOrigin = origin.toString()
                "submit" -> if (isMain) browser.onLoginSubmit(tab, origin.toString(), m.optString("u"), m.optString("p"))
            }
        }
        if (!atStart) return
        // Umleitungen in iframes sieht nur WebView selbst: Fehlt dort das Skript, wird es nachgereicht.
        val late = "setTimeout(()=>{if(b.r||!location.hostname)return;b.addEventListener('message',function f(e){" +
            "b.removeEventListener('message',f);if(!b.r)(0,eval)(e.data)});b.postMessage('{\"t\":\"host\"}')});"
        val forms = "if(window!==top)return;const post=b.postMessage.bind(b);const __oxform=m=>post(JSON.stringify(m));${Native.formsScript()}"
        WebViewCompat.addDocumentStartJavaScript(this, "(()=>{const b=window.$bridge;if(!b)return;$late$forms\n})();", setOf("*"))
    }

    private fun clientHints() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)) return
        val old = WebSettingsCompat.getUserAgentMetadata(settings)
        val brands = old.brandVersionList.filter { !it.brand.contains("WebView") }
        val next = UserAgentMetadata.Builder(old).setBrandVersionList(brands).setMobile(!desktop).setPlatform(if (desktop) "Linux" else "Android")
        WebSettingsCompat.setUserAgentMetadata(settings, next.build())
    }

    fun requestDesktop(on: Boolean) {
        desktop = on
        val version = Regex("Chrome/[\\d.]+").find(mobileAgent)?.value ?: "Chrome/140.0.0.0"
        settings.userAgentString = if (on) "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) $version Safari/537.36" else mobileAgent
        clientHints()
        reload()
    }

    /** Filterskript, das nur auf dem Host von [url] und in dessen leeren iframes läuft. */
    private fun guard(url: String, script: String) =
        "(()=>{let h=location.hostname;try{h=h||parent.location.hostname}catch{}if(h!==${JSONObject.quote(Uri.parse(url).host)})return;" +
            "const b=window.$bridge;let __oxq;if(b){b.r=1;const post=b.postMessage.bind(b);let cb;b.addEventListener('message',e=>cb?.(e.data));" +
            "__oxq=(c,i,x,f)=>{cb=f;post(JSON.stringify({t:'css',c,i,x}))}}\n$script\n})();"

    private fun register(url: String, script: String) {
        val host = Uri.parse(url).host ?: return
        if (!atStart || gone || script.isEmpty() || host in scripts) return
        scripts[host] = runCatching { WebViewCompat.addDocumentStartJavaScript(this, guard(url, script), setOf("*")) }.getOrNull()
    }

    /** Muss auf dem Hauptthread laufen, bevor das Dokument von [url] entsteht. */
    private fun prepare(url: String) {
        if (atStart && Uri.parse(url).host !in scripts) register(url, Native.pageScript(url))
    }

    /** Wie [prepare], aber vom Netzwerk-Thread aus: hält die Anfrage kurz auf, bis das Skript angemeldet ist. */
    private fun prepareFromNetwork(url: String) {
        if (!atStart || Uri.parse(url).host in scripts || !Native.activeOn(top)) return
        val script = Native.pageScript(url)
        if (script.isEmpty()) return
        val ready = CountDownLatch(1)
        main.post { register(url, script); ready.countDown() }
        ready.await(500, TimeUnit.MILLISECONDS)
    }

    /** Nach Umschalten des Schutzes: Skripte verwerfen und Seite neu laden. */
    fun resetFilters() {
        scripts.values.toList().forEach { it?.remove() }
        scripts.clear()
        url?.let(::prepare)
        reload()
    }

    /** Lädt [url]. Beim Kaltstart entpackt der Kern noch die Filter; darauf wartet nicht der Hauptthread. */
    fun open(url: String, byUser: Boolean = true) {
        wanted = byUser
        top = url
        opening = url
        thread {
            val clean = strip(url) ?: url
            val script = Native.pageScript(clean)
            main.post {
                if (gone || opening !== url) return@post
                top = clean
                register(clean, script)
                loadUrl(clean)
            }
        }
    }

    /** Taut einen eingefrorenen Tab auf; `false`, wenn der Zustand nicht zu gebrauchen ist. */
    fun thaw(state: Bundle, url: String): Boolean {
        wanted = true
        top = url
        prepare(url)
        return restoreState(state) != null
    }

    override fun destroy() {
        gone = true
        super.destroy()
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            popupOf = null
            dialogs = 0
        }
        return super.onTouchEvent(event)
    }

    /**
     * Verhindert, dass ein Pop-up, eine Umleitung oder ein untergeschobener Klick zu Werbung führt. Tippt der
     * Nutzer auf einen Link, der sichtbar genau dorthin zeigt, ist das seine Entscheidung.
     */
    private fun blockAd(url: String, request: WebResourceRequest): Boolean {
        val opener = popupOf
        if (opener == null) {
            if (!request.isRedirect) wanted = request.hasGesture() && hitTestResult.extra == url
            if (wanted) return false
        }
        if (!browser.popupGuard || !isAd(url, opener ?: committed ?: top, if (opener != null) "popup" else "navigation")) return false
        main.post { discard(if (opener == null) "Weiterleitung zu Werbung blockiert: ${hostOf(url)}" else null) }
        return true
    }

    private fun discard(message: String?) {
        browser.onBlocked(tab)
        browser.abandon(tab)
        message?.let(browser::toast)
    }

    /** Eine Navigation hat keine Seite ergeben. */
    fun settle() {
        top = committed.orEmpty()
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        browser.onPageScroll(tab, t - oldt, t, !canScrollVertically(1))
    }

    private inner class Client : WebViewClient() {
        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
            val url = request.url.toString()
            if (request.isForMainFrame) {
                val opener = popupOf
                if (opener != null && browser.popupGuard && isAd(url, opener, "popup")) {
                    main.post { discard(null) }
                    return blocked
                }
                top = url
                prepareFromNetwork(url)
                return null
            }
            val result = filter(request, top)
            if (result != null) main.post { browser.onBlocked(tab) } else if (request.wantsPage) prepareFromNetwork(url)
            return result
        }

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url.toString()
            if (!url.startsWith("http")) return external(url, request)
            if (!request.isForMainFrame) return false
            if (blockAd(url, request)) return true
            // Tracking-Parameter vor dem Laden entfernen.
            if (!request.isRedirect && strip(url) != null) {
                open(url, wanted)
                return true
            }
            top = url
            prepare(url)
            return false
        }

        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            handler.cancel()
            if (hostOf(error.url) == hostOf(top)) browser.toast("Unsichere Verbindung zu ${hostOf(error.url)} blockiert")
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            top = url
            tab.blocked = 0
            tab.loading = true
            tab.loginOrigin = null
            sync(url)
            if (url.startsWith("http")) browser.reveal(tab)
            if (!atStart) Native.pageScript(url).let { if (it.isNotEmpty()) evaluateJavascript(guard(url, it), null) }
        }

        override fun onPageCommitVisible(view: WebView, url: String) = readColor()

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            top = url
            if (url.startsWith("http")) committed = url
            sync(url)
            // Einseitige Apps tauschen den Inhalt erst nach dem Adresswechsel aus.
            removeCallbacks(recolor)
            postDelayed(recolor, 400)
        }

        override fun onPageFinished(view: WebView, url: String) {
            tab.loading = false
            sync(url)
            browser.onLoaded(tab)
            readColor()
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            browser.onCrash(tab, detail.didCrash())
            return true
        }

        private fun sync(url: String) {
            if (url.startsWith("http")) {
                if (Uri.parse(tab.url).host != Uri.parse(url).host) tab.icon = null
                tab.url = url
            }
            tab.canBack = canGoBack()
            tab.canForward = canGoForward()
        }
    }

    /** Farbe am oberen Seitenrand, für den Bereich unter der Statusleiste. */
    private fun readColor() {
        if (gone) return
        evaluateJavascript(
            "(()=>{const m=document.querySelector('meta[name=theme-color]:not([media*=dark])');const p=c=>{const x=document.createElement('canvas').getContext('2d');" +
                "x.fillStyle=c;x.fillRect(0,0,1,1);const d=x.getImageData(0,0,1,1).data;return d[3]>250?(d[0]<<16|d[1]<<8|d[2]):null};" +
                "let e=document.elementFromPoint(innerWidth/2,2);while(e){const c=p(getComputedStyle(e).backgroundColor);if(c!==null)return c;e=e.parentElement}" +
                // Der Hintergrund von <body> füllt den ganzen Bildschirm, auch neben <body>.
                "const b=document.body&&p(getComputedStyle(document.body).backgroundColor);if(b!=null)return b;return m?p(m.content)??0xffffff:0xffffff})()",
        ) { it.toIntOrNull()?.let { c -> tab.color = 0xFF000000.toInt() or c } }
    }

    /** Links in andere Apps (mailto:, tel:, intent: …) nur nach einem Tippen des Nutzers. */
    private fun external(url: String, request: WebResourceRequest): Boolean {
        val scheme = url.substringBefore(':').lowercase()
        if (scheme in setOf("about", "blob", "data", "javascript")) return false
        if (request.isForMainFrame) main.post { browser.abandon(tab) }
        if (!request.hasGesture() || scheme == "file" || scheme == "content") return true
        val intent = runCatching {
            if (scheme == "intent") Intent.parseUri(url, Intent.URI_INTENT_SCHEME) else Intent(Intent.ACTION_VIEW, Uri.parse(url))
        }.getOrNull() ?: return true
        // Webadressen in intent:-Links kämen sonst als neuer Tab zurück, am Pop-up-Schutz vorbei.
        val web = intent.dataString.orEmpty()
        if (web.startsWith("http") && (intent.`package` ?: context.packageName) == context.packageName) return follow(web, request)
        // Webseiten dürfen keine beliebigen Komponenten starten.
        intent.component = null
        intent.selector = null
        intent.addCategory(Intent.CATEGORY_BROWSABLE)
        val opened = runCatching { browser.activity.startActivity(intent) }.isSuccess
        if (!opened) {
            val fallback = intent.getStringExtra("browser_fallback_url")
            if (fallback != null && fallback.startsWith("http")) follow(fallback, request) else browser.toast("Keine passende App gefunden")
        }
        return true
    }

    /** Öffnet eine Webadresse, die in einem intent:-Link steckte. */
    private fun follow(url: String, request: WebResourceRequest): Boolean {
        // Nach dem schon eingereihten `abandon`, das ein leeres Pop-up schließt.
        if (request.isForMainFrame && !blockAd(url, request)) main.post { if (!gone) open(url, false) }
        return true
    }

    private fun download(url: String, agent: String, disposition: String?, mime: String?) {
        val source = popupOf ?: committed ?: top
        main.post { browser.abandon(tab) }
        if (browser.popupGuard && isAd(url, source, "navigation")) return browser.onBlocked(tab)
        if (!url.startsWith("http")) return browser.toast("Dieser Download wird nicht unterstützt")
        val name = URLUtil.guessFileName(url, disposition, mime)
        val request = DownloadManager.Request(Uri.parse(url))
            .addRequestHeader("User-Agent", agent)
            .setTitle(name)
            .setMimeType(mime)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
        CookieManager.getInstance().getCookie(url)?.let { request.addRequestHeader("Cookie", it) }
        runCatching { context.getSystemService(DownloadManager::class.java).enqueue(request) }
            .onSuccess { browser.toast("Download gestartet: $name") }
            .onFailure { browser.toast("Download fehlgeschlagen") }
    }

    private inner class Chrome : WebChromeClient() {
        override fun onProgressChanged(view: WebView, progress: Int) {
            tab.progress = progress / 100f
        }

        override fun onReceivedTitle(view: WebView, title: String?) {
            tab.title = title.orEmpty()
            // Ein leeres Pop-up trägt noch die Adresse seines Öffners.
            if (committed == tab.url) browser.onTitle(tab)
        }

        override fun onReceivedIcon(view: WebView, icon: Bitmap?) {
            tab.icon = icon
        }

        override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, result: Message): Boolean {
            if (browser.popupGuard && !isUserGesture) {
                browser.onBlocked(tab)
                return false
            }
            val page = browser.openPopup(tab, committed ?: tab.url)
            (result.obj as WebViewTransport).webView = page
            result.sendToTarget()
            main.post(page::hook)
            return true
        }

        // Nicht sofort: Die Webview darf nicht mitten in ihrem eigenen Rückruf zerstört werden.
        override fun onCloseWindow(window: WebView) {
            main.post { browser.close(tab) }
        }

        /** Dialoge aus dem Hintergrund, aus unberührten Pop-ups oder in Serie sperren den Nutzer nur ein. */
        private fun spam() = tab !== browser.current || popupOf != null || ++dialogs > 3

        override fun onJsAlert(view: WebView, url: String, message: String, result: JsResult) = spam().also { if (it) result.cancel() }
        override fun onJsConfirm(view: WebView, url: String, message: String, result: JsResult) = spam().also { if (it) result.cancel() }
        override fun onJsPrompt(view: WebView, url: String, message: String, default: String?, result: JsPromptResult) = spam().also { if (it) result.cancel() }
        override fun onJsBeforeUnload(view: WebView, url: String, message: String, result: JsResult) = spam().also { if (it) result.confirm() }

        override fun onShowCustomView(view: View, callback: CustomViewCallback) =
            if (tab === browser.current) browser.showFullscreen(view, callback) else callback.onCustomViewHidden()
        override fun onHideCustomView() = browser.hideFullscreen()
        override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams) =
            browser.activity.chooseFile(callback, params)

        override fun onPermissionRequest(request: PermissionRequest) = if (tab === browser.current) browser.activity.askPagePermission(request) else request.deny()
        override fun onPermissionRequestCanceled(request: PermissionRequest) = if (tab === browser.current) browser.activity.cancelAsk() else Unit
        override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) =
            if (tab === browser.current) browser.activity.askLocation(origin, callback) else callback.invoke(origin, false, false)
        override fun onGeolocationPermissionsHidePrompt() = if (tab === browser.current) browser.activity.cancelAsk() else Unit
    }
}
