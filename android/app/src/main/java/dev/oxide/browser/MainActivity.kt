package dev.oxide.browser

import android.Manifest
import android.app.SearchManager
import android.app.role.RoleManager
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Rect
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.os.SystemClock
import android.provider.DocumentsContract
import android.view.PixelCopy
import android.view.WindowManager
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebStorage
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.graphics.ColorUtils
import androidx.core.graphics.createBitmap
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.lifecycleScope
import dev.oxide.browser.ui.OxideTheme
import dev.oxide.browser.ui.OxideUi
import dev.oxide.browser.ui.isDark
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import org.json.JSONObject
import kotlin.coroutines.resume

/** Nach so langer Zeit im Hintergrund schließt sich der Tresor. */
private const val LOCK_AFTER = 60_000L

/** Kennzeichnet kopierte Passwörter in der Zwischenablage. */
private const val SECRET = "Oxide"
private val clipTimer = Handler(Looper.getMainLooper())

/** Frage (meist einer Webseite), die der Nutzer in der App beantwortet. */
class Ask(val site: String, val what: String, val title: String = "$site möchte", val yes: String = "Erlauben", val no: String = "Ablehnen", val answer: (Boolean) -> Unit)

class MainActivity : ComponentActivity() {
    lateinit var browser: Browser
        private set
    var ask by mutableStateOf<Ask?>(null)
        private set

    private var files: ValueCallback<Array<Uri>>? = null
    private var afterPermissions: ((Boolean) -> Unit)? = null
    private var lockJob: Job? = null
    private var stopped = 0L

    private val filePicker = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        files?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(r.resultCode, r.data))
        files = null
    }
    private val importPicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> uri?.let(::import) }
    private val permissions = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { r ->
        afterPermissions?.invoke(r.values.any { it })
        afterPermissions = null
    }
    private val role = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (isDefault()) browser.toast("Oxide ist jetzt dein Standardbrowser")
    }

    override fun onCreate(state: Bundle?) {
        enableEdgeToEdge(SystemBarStyle.dark(0), SystemBarStyle.dark(0))
        super.onCreate(state)
        window.isNavigationBarContrastEnforced = false
        window.attributes = window.attributes.apply { layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES }
        // Volle Bildwiederholrate (90/120 Hz) für die Animationen.
        display?.let { d ->
            val best = d.supportedModes.filter { it.physicalWidth == d.mode.physicalWidth }.maxByOrNull { it.refreshRate }
            if (best != null) window.attributes = window.attributes.apply { preferredDisplayModeId = best.modeId }
        }
        browser = Browser(this, lifecycleScope)
        val crash = CrashLog.take(this)
        // Nach einem Absturz nicht gleich wieder die Seite laden, die ihn vielleicht ausgelöst hat.
        browser.restore(fresh = crash != null)
        if (crash != null) offerReport(crash)
        if (state == null) handle(intent)
        setContent {
            OxideTheme(browser.settings["theme"]) {
                val dark = isDark(browser.settings["theme"])
                val tab = browser.current
                val lightTop = if (tab.url.isEmpty() || browser.sheet != null) !dark else tab.edgeLight ?: (ColorUtils.calculateLuminance(tab.color) > .5)
                LaunchedEffect(lightTop) { WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightStatusBars = lightTop }
                LaunchedEffect(browser.settings["immersive"]) { if (browser.fullscreen == null) applyBars() }
                LaunchedEffect(browser.sheet == Sheet.Vault) {
                    // Passwörter weder in Screenshots noch in der App-Übersicht zeigen.
                    if (browser.sheet == Sheet.Vault) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                }
                OxideUi(browser)
            }
        }
        lifecycleScope.launch {
            delay(5000)
            runCatching { Native.call("filters_update", "max_age_hours" to 24) }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent) {
        val target = when (intent.action) {
            Intent.ACTION_VIEW -> intent.dataString?.takeIf { it.startsWith("http://") || it.startsWith("https://") }
            Intent.ACTION_WEB_SEARCH -> intent.getStringExtra(SearchManager.QUERY)?.let { Native.now("resolve", "input" to it) as String }
            else -> null
        } ?: return
        if (browser.current.url.isNotEmpty()) browser.newTab()
        browser.go(target)
    }

    override fun onStart() {
        super.onStart()
        lockJob?.cancel()
        // Im Hintergrund friert Android den Prozess ein, dann läuft `lockJob` nie ab.
        if (stopped > 0 && SystemClock.elapsedRealtime() - stopped >= LOCK_AFTER) browser.lockVault()
        browser.resume()
    }

    override fun onStop() {
        super.onStop()
        stopped = SystemClock.elapsedRealtime()
        browser.save(now = true)
        CookieManager.getInstance().flush()
        if (!isChangingConfigurations) browser.pause()
        lockJob = lifecycleScope.launch {
            delay(LOCK_AFTER)
            browser.lockVault()
        }
    }

    override fun onDestroy() {
        browser.destroy()
        super.onDestroy()
    }

    // --- Bildschirm ----------------------------------------------------------------------------

    private fun applyBars() = WindowCompat.getInsetsController(window, window.decorView).run {
        systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        show(WindowInsetsCompat.Type.systemBars())
        if (browser.flag("immersive", false)) hide(WindowInsetsCompat.Type.statusBars())
    }

    /** Vollbildvideo: alle Leisten weg, Drehung nach Sensor. */
    fun videoMode(on: Boolean) {
        requestedOrientation = if (on) ActivityInfo.SCREEN_ORIENTATION_SENSOR else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        if (on) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            WindowCompat.getInsetsController(window, window.decorView).hide(WindowInsetsCompat.Type.systemBars())
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            applyBars()
        }
    }

    /** Verkleinertes Bild des Fensters bis [bottom] Pixel über dem unteren Rand (ohne die Leiste). */
    suspend fun screenshot(bottom: Int) = suspendCancellableCoroutine { done ->
        val view = window.decorView
        val area = Rect(0, 0, view.width, view.height - bottom)
        if (area.isEmpty) return@suspendCancellableCoroutine done.resume(null)
        val image = createBitmap(area.width() / 3, area.height() / 3, Bitmap.Config.RGB_565)
        runCatching {
            PixelCopy.request(window, area, image, { result -> if (done.isActive) done.resume(image.asImageBitmap().takeIf { result == PixelCopy.SUCCESS }) }, view.handler)
        }.onFailure { if (done.isActive) done.resume(null) }
    }

    /** Liest die Pixelzeile bei [y] vom fertigen Bildschirminhalt ab, stark verkleinert, damit Text darin verschwimmt. */
    suspend fun readEdge(y: Int): Bitmap? = suspendCancellableCoroutine { done ->
        val view = window.decorView
        val area = Rect(0, y, view.width, y + 2)
        if (view.width == 0 || area.bottom > view.height) return@suspendCancellableCoroutine done.resume(null)
        val image = createBitmap(24, 1)
        runCatching {
            PixelCopy.request(window, area, image, { result -> if (done.isActive) done.resume(image.takeIf { result == PixelCopy.SUCCESS }) }, view.handler)
        }.onFailure { if (done.isActive) done.resume(null) }
    }

    // --- Anfragen von Seiten -------------------------------------------------------------------------

    fun chooseFile(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean {
        files?.onReceiveValue(null)
        files = callback
        val types = params.acceptTypes.flatMap { it.split(",") }.map { it.trim() }.mapNotNull {
            if (it.startsWith(".")) MimeTypeMap.getSingleton().getMimeTypeFromExtension(it.drop(1).lowercase()) ?: "*/*" else it.takeIf { "/" in it }
        }
        val intent = params.createIntent().apply {
            // createIntent() reicht mehrere Typen als einen ungültigen weiter.
            type = types.singleOrNull() ?: "*/*"
            if (types.size > 1) putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
            if (params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE) putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        return runCatching { filePicker.launch(intent) }.onFailure { files = null }.isSuccess
    }

    private fun question(site: String, what: String, answer: (Boolean) -> Unit) {
        ask?.answer(false)
        ask = Ask(hostOf(site), what) { yes -> ask = null; answer(yes) }
    }

    /** Die fragende Seite ist nicht mehr zu sehen. */
    fun cancelAsk() {
        ask?.answer(false)
    }

    private fun withPermissions(names: List<String>, then: (Boolean) -> Unit) {
        val missing = names.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) return then(true)
        afterPermissions?.invoke(false)
        afterPermissions = then
        permissions.launch(missing.toTypedArray())
    }

    fun askPagePermission(request: PermissionRequest) {
        val known = mapOf(
            PermissionRequest.RESOURCE_VIDEO_CAPTURE to ("Kamera" to Manifest.permission.CAMERA),
            PermissionRequest.RESOURCE_AUDIO_CAPTURE to ("Mikrofon" to Manifest.permission.RECORD_AUDIO),
        )
        val wanted = request.resources.filter { it in known }
        // Kopierschutz (Streamingdienste) braucht keine Rückfrage, alles Unbekannte wird abgelehnt.
        if (wanted.isEmpty()) {
            val drm = request.resources.filter { it == PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID }
            return if (drm.isEmpty()) request.deny() else request.grant(drm.toTypedArray())
        }
        question(request.origin.toString(), wanted.joinToString(" und ") { known.getValue(it).first } + " verwenden") { yes ->
            if (!yes) request.deny()
            else withPermissions(wanted.map { known.getValue(it).second }) {
                val granted = wanted.filter { checkSelfPermission(known.getValue(it).second) == PackageManager.PERMISSION_GRANTED }
                if (granted.isEmpty()) request.deny() else request.grant(granted.toTypedArray())
            }
        }
    }

    fun askLocation(origin: String, callback: GeolocationPermissions.Callback) = question(origin, "deinen Standort sehen") { yes ->
        if (!yes) callback.invoke(origin, false, false)
        else withPermissions(listOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)) { callback.invoke(origin, it, false) }
    }

    // --- Import -----------------------------------------------------------------------------------

    fun pickImport() = importPicker.launch(arrayOf("*/*"))

    private fun import(uri: Uri) {
        browser.importing = true
        lifecycleScope.launch {
            try {
                val r = Native.import(this@MainActivity, uri)
                val passwords = r.getInt("passwords")
                browser.toast("Importiert: $passwords Passwörter, ${r.getInt("history")} Verlaufseinträge, ${r.getInt("bookmarks")} Lesezeichen")
                if (passwords > 0) browser.leftover = uri
                browser.sheet = Sheet.Import
            } catch (e: Exception) {
                if (e is CoreError && e.code in listOf("vault_locked", "vault_missing")) {
                    browser.afterUnlock = { import(uri) }
                    browser.sheet = Sheet.Vault
                } else browser.toast(e.message ?: "Import fehlgeschlagen")
            } finally {
                browser.importing = false
            }
        }
    }

    /** Löscht die unverschlüsselte Passwortdatei nach dem Import. */
    fun deleteLeftover() {
        val uri = browser.leftover ?: return
        val gone = runCatching { DocumentsContract.deleteDocument(contentResolver, uri) }.getOrDefault(false)
        browser.toast(if (gone) "Datei gelöscht" else "Bitte lösche die Datei in deiner Dateien-App")
        browser.leftover = null
    }

    // --- Verschiedenes -------------------------------------------------------------------------------

    fun share(url: String) = startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url), null))

    private fun offerReport(report: String) {
        ask = Ask("Oxide", "Der Bericht nennt nur technische Details, keine Seiten oder Eingaben. Er wird nirgendwohin gesendet.", "Oxide ist abgestürzt", "Bericht kopieren", "Verwerfen") { yes ->
            ask = null
            if (yes) {
                getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Absturzbericht", report))
                browser.toast("Bericht kopiert")
            }
        }
    }

    fun copySecret(text: String) {
        val clipboard = getSystemService(ClipboardManager::class.java)
        val clip = ClipData.newPlainText(SECRET, text)
        // ClipDescription.EXTRA_IS_SENSITIVE: Android zeigt dann keine Vorschau des Inhalts.
        clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        clipboard.setPrimaryClip(clip)
        browser.toast("Kopiert – wird in 30 s aus der Zwischenablage gelöscht")
        // Unabhängig von der Activity: Zum Einfügen wechselt man meist die App.
        clipTimer.removeCallbacksAndMessages(null)
        clipTimer.postDelayed({
            // Im Hintergrund ist die Beschreibung nicht lesbar (null); dann lieber löschen.
            if (clipboard.primaryClipDescription?.let { it.label == SECRET } != false) clipboard.clearPrimaryClip()
        }, 30_000)
    }

    fun isDefault() = getSystemService(RoleManager::class.java).isRoleHeld(RoleManager.ROLE_BROWSER)
    fun becomeDefault() = role.launch(getSystemService(RoleManager::class.java).createRequestRoleIntent(RoleManager.ROLE_BROWSER))

    fun clearData() {
        CookieManager.getInstance().removeAllCookies(null)
        WebStorage.getInstance().deleteAllData()
        browser.current.page?.clearCache(true) ?: Page(this, browser, Tab(-1)).run { clearCache(true); destroy() }
        browser.toast("Browserdaten gelöscht")
    }

    suspend fun enableBiometric(): Boolean {
        val wrapped = runCatching { Biometric.wrap(this, Native.call("vault_export_key") as String) }.getOrElse {
            if (it is CancellationException) throw it
            browser.toast("Das hat nicht geklappt")
            null
        } ?: return false
        browser.set("biometric", wrapped)
        return true
    }

    /** `true`, wenn der Tresor danach offen ist. */
    suspend fun unlockWithBiometric(): Boolean {
        val wrapped = browser.settings["biometric"] as? String ?: return false
        if (wrapped.isEmpty()) return false
        return try {
            val key = Biometric.unwrap(this, wrapped) ?: return false
            Native.call("vault_unlock_key", "key" to key)
            true
        } catch (e: CancellationException) {
            throw e // Nur die Ansicht wurde geschlossen; der Schlüssel ist noch gut.
        } catch (_: Exception) {
            // Neue Biometrie eingerichtet oder Schlüssel verloren: Master-Passwort nötig.
            forgetBiometric()
            browser.toast("Bitte einmal mit dem Master-Passwort entsperren")
            false
        }
    }

    fun forgetBiometric() {
        browser.set("biometric", "")
        Biometric.forget()
    }
}
