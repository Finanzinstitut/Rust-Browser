package dev.oxide.browser

import android.annotation.SuppressLint
import android.app.DownloadManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.View
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ServiceWorkerClient
import android.webkit.ServiceWorkerController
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
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

private val main = Handler(Looper.getMainLooper())
private val blocked get() = WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

/** Fragt den Rust-Kern und übersetzt die Entscheidung; `null` = normal laden. */
private fun filter(request: WebResourceRequest, page: String): WebResourceResponse? {
    val url = request.url.toString()
    if (!url.startsWith("http")) return null
    val headers = request.requestHeaders.orEmpty()
    fun header(name: String) = headers.entries.firstOrNull { it.key.equals(name, true) }?.value.orEmpty()
    val source = page.ifEmpty { header("Referer") }
    val verdict = Native.check(url, source, header("Accept"), header("Sec-Fetch-Dest"), request.method ?: "GET") ?: return null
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
        override fun shouldInterceptRequest(request: WebResourceRequest) = filter(request, "")
    })
}

/** Eine Webview samt Filterung. Alles Sichtbare landet im zugehörigen [Tab]. */
@SuppressLint("SetJavaScriptEnabled", "ViewConstructor", "RequiresFeature")
class Page(context: Context, private val browser: Browser, private val tab: Tab) : WebView(context) {
    /** Adresse des obersten Dokuments; wird auch von Netzwerk-Threads gelesen. */
    @Volatile
    private var top = ""

    /** Host → Filterskript, das WebView vor jedem Seitenskript ausführt. */
    private val scripts = HashMap<String, ScriptHandler?>()
    private val bridge = "ox" + SecureRandom().nextLong().toULong().toString(36)
    private val messages = WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
    private val atStart = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)

    /** Öffner-Adresse, solange ein Pop-up noch keine eigene Adresse hat. */
    var popupOf: String? = null
    private val mobileAgent: String
    var desktop = false
        private set

    init {
        setBackgroundColor(0xFFFFFFFF.toInt())
        isVerticalScrollBarEnabled = true
        overScrollMode = OVER_SCROLL_IF_CONTENT_SCROLLS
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
        if (messages) {
            WebViewCompat.addWebMessageListener(this, bridge, setOf("*")) { _, message, origin, isMain, reply ->
                val m = runCatching { JSONObject(message.data ?: "") }.getOrNull() ?: return@addWebMessageListener
                when (m.optString("t")) {
                    "css" -> {
                        val css = Native.genericCss(JSONArray(listOf(m.optJSONArray("c"), m.optJSONArray("i"), m.optJSONArray("x"))).toString())
                        if (css.isNotEmpty()) reply.postMessage(css)
                    }
                    // Nur das oberste Dokument darf den Tresor ansprechen; `origin` stammt von WebView, nicht von der Seite.
                    "login" -> if (isMain) browser.onLoginForm(tab, origin.toString())
                    "submit" -> if (isMain) browser.onLoginSubmit(tab, origin.toString(), m.optString("u"), m.optString("p"))
                }
            }
            if (atStart) {
                WebViewCompat.addDocumentStartJavaScript(
                    this,
                    "(()=>{const b=window.$bridge;if(!b||window!==top)return;const post=b.postMessage.bind(b);" +
                        "const __oxform=m=>post(JSON.stringify(m));${Native.formsScript()}\n})();",
                    setOf("*"),
                )
            }
        }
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

    /** Muss auf dem Hauptthread laufen, bevor das Dokument von [url] entsteht. */
    private fun prepare(url: String) {
        if (!atStart) return
        val host = Uri.parse(url).host ?: return
        if (host in scripts) return
        val script = Native.pageScript(url)
        if (script.isEmpty()) return
        val guarded = "if(location.hostname===${JSONObject.quote(host)}){(()=>{const b=window.$bridge;let __oxq;" +
            "if(b){const post=b.postMessage.bind(b);let cb;b.addEventListener('message',e=>cb?.(e.data));" +
            "__oxq=(c,i,x,f)=>{cb=f;post(JSON.stringify({t:'css',c,i,x}))}}\n$script\n})();}"
        scripts[host] = runCatching { WebViewCompat.addDocumentStartJavaScript(this, guarded, setOf("*")) }.getOrNull()
    }

    /** Nach Umschalten des Schutzes: Skripte verwerfen und Seite neu laden. */
    fun resetFilters() {
        scripts.values.forEach { it?.remove() }
        scripts.clear()
        url?.let(::prepare)
        reload()
    }

    fun open(url: String) {
        prepare(url)
        top = url
        loadUrl(url)
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        browser.onPageScroll(tab, t - oldt, t, !canScrollVertically(1))
    }

    private inner class Client : WebViewClient() {
        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
            val url = request.url.toString()
            if (request.isForMainFrame) {
                top = url
                return null
            }
            val result = filter(request, top)
            if (result != null) {
                main.post { browser.onBlocked(tab) }
            } else if (request.requestHeaders?.get("Accept")?.contains("text/html") == true) {
                // iframe: Filterskript registrieren, bevor die Antwort eintrifft.
                val ready = CountDownLatch(1)
                main.post { prepare(url); ready.countDown() }
                ready.await(150, TimeUnit.MILLISECONDS)
            }
            return result
        }

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url.toString()
            if (!url.startsWith("http")) return external(url, request)
            if (!request.isForMainFrame) return false
            popupOf?.let { opener ->
                popupOf = null
                if (browser.popupGuard && Native.check(url, opener, "", "popup", "GET") != null) {
                    main.post { browser.onBlocked(tab); browser.close(tab) }
                    return true
                }
            }
            // Tracking-Parameter vor dem Laden entfernen.
            val verdict = if (request.isRedirect) null else Native.check(url, url, "", "document", "GET")
            if (verdict != null && verdict[0].toInt() == 1) {
                open(String(verdict, 1, verdict.size - 1))
                return true
            }
            prepare(url)
            return false
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            top = url
            tab.blocked = 0
            tab.loading = true
            tab.loginOrigin = null
            sync(url)
        }

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            top = url
            sync(url)
        }

        override fun onPageFinished(view: WebView, url: String) {
            tab.loading = false
            sync(url)
            browser.onLoaded(tab)
            readColor()
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            browser.onCrash(tab)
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
        evaluateJavascript(
            "(()=>{const m=document.querySelector('meta[name=theme-color]:not([media*=dark])');const p=c=>{const x=document.createElement('canvas').getContext('2d');" +
                "x.fillStyle=c;x.fillRect(0,0,1,1);const d=x.getImageData(0,0,1,1).data;return d[3]>250?(d[0]<<16|d[1]<<8|d[2]):null};" +
                "let e=document.elementFromPoint(innerWidth/2,2);while(e){const c=p(getComputedStyle(e).backgroundColor);if(c!==null)return c;e=e.parentElement}" +
                "return m?p(m.content):0xffffff})()",
        ) { it.toIntOrNull()?.let { c -> tab.color = 0xFF000000.toInt() or c } }
    }

    /** Links in andere Apps (mailto:, tel:, intent: …) nur nach einem Tippen des Nutzers. */
    private fun external(url: String, request: WebResourceRequest): Boolean {
        if (!request.hasGesture()) return true
        val intent = runCatching {
            if (url.startsWith("intent:")) Intent.parseUri(url, Intent.URI_INTENT_SCHEME) else Intent(Intent.ACTION_VIEW, Uri.parse(url))
        }.getOrNull() ?: return true
        // Webseiten dürfen keine beliebigen Komponenten starten.
        intent.component = null
        intent.selector = null
        intent.addCategory(Intent.CATEGORY_BROWSABLE)
        val opened = runCatching { browser.activity.startActivity(intent) }.isSuccess
        if (!opened) {
            val fallback = intent.getStringExtra("browser_fallback_url")
            if (fallback != null && fallback.startsWith("http")) open(fallback) else browser.toast("Keine passende App gefunden")
        }
        return true
    }

    private fun download(url: String, agent: String, disposition: String?, mime: String?) {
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
            browser.onTitle(tab)
        }

        override fun onReceivedIcon(view: WebView, icon: Bitmap?) {
            tab.icon = icon
        }

        override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, result: Message): Boolean {
            if (browser.popupGuard && !isUserGesture) {
                browser.onBlocked(tab)
                return false
            }
            val page = browser.openPopup(tab, tab.url)
            (result.obj as WebViewTransport).webView = page
            result.sendToTarget()
            return true
        }

        override fun onCloseWindow(window: WebView) = browser.close(tab)
        override fun onShowCustomView(view: View, callback: CustomViewCallback) = browser.showFullscreen(view, callback)
        override fun onHideCustomView() = browser.hideFullscreen()
        override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams) =
            browser.activity.chooseFile(callback, params)

        override fun onPermissionRequest(request: PermissionRequest) = browser.activity.askPagePermission(request)
        override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) =
            browser.activity.askLocation(origin, callback)
    }
}
