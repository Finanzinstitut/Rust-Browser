package dev.oxide.browser.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.oxide.browser.BuildConfig
import dev.oxide.browser.Biometric
import dev.oxide.browser.Browser
import dev.oxide.browser.CoreError
import dev.oxide.browser.Native
import dev.oxide.browser.Sheet
import dev.oxide.browser.hostOf
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.text.NumberFormat
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

private val DAY = DateTimeFormatter.ofPattern("EEEE, d. MMMM", Locale.GERMAN)
private val TIME = DateTimeFormatter.ofPattern("HH:mm")
private val STAMP = DateTimeFormatter.ofPattern("d. MMMM, HH:mm", Locale.GERMAN)
private fun local(ms: Long) = Instant.ofEpochMilli(ms).atZone(ZoneId.systemDefault())
private fun day(date: LocalDate) = when (date) {
    LocalDate.now() -> "Heute"
    LocalDate.now().minusDays(1) -> "Gestern"
    else -> date.format(DAY)
}

@Composable
fun HistoryView(browser: Browser) {
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var items by remember { mutableStateOf<List<JSONObject>?>(null) }
    LaunchedEffect(query) { if (query.isNotEmpty()) delay(120); items = Native.list("history", "query" to query, "limit" to 400) }
    Title("Verlauf") { ConfirmButton("Leeren") { scope.launch { Native.call("history_delete"); items = emptyList(); browser.toast("Verlauf gelöscht") } } }
    Field(query, { query = it }, "Verlauf durchsuchen", icon = Ic.Search)
    val list = items ?: return
    if (list.isEmpty()) return Empty(Ic.Clock, if (query.isEmpty()) "Dein Verlauf ist leer" else "Nichts gefunden")
    LazyColumn(Modifier.fillMaxSize()) {
        var n = 0
        list.groupBy { local(it.getLong("last")).toLocalDate() }.forEach { (date, visits) ->
            val first = n
            n += visits.size
            // Eigener Grund, sonst scrollen die Einträge lesbar unter der Überschrift durch.
            stickyHeader(date) { Box(Modifier.padding(vertical = 6.dp).clip(CircleShape).background(LocalPalette.current.ink).padding(horizontal = 6.dp)) { Label(day(date), 4.dp) } }
            itemsIndexed(visits, key = { _, v -> v.getString("url") }) { i, v ->
                val url = v.getString("url")
                Item(v.getString("title").ifEmpty { url }, url, { Avatar(hostOf(url), 40.dp, 14.dp) }, Modifier.animateItem().enter(first + i), { browser.go(url) }) {
                    Text(local(v.getLong("last")).format(TIME), color = LocalPalette.current.faint, fontSize = 12.sp)
                    RoundButton(Ic.Close, "Entfernen", size = 38.dp, tint = LocalPalette.current.dim) { scope.launch { Native.call("history_delete", "url" to url); items = items?.minus(v) } }
                }
            }
        }
    }
}

@Composable
fun BookmarksView(browser: Browser) {
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var items by remember { mutableStateOf<List<JSONObject>?>(null) }
    LaunchedEffect(query) { items = Native.list("bookmarks", "query" to query) }
    Title("Lesezeichen")
    Field(query, { query = it }, "Lesezeichen durchsuchen", icon = Ic.Search)
    val list = items ?: return
    if (list.isEmpty()) return Empty(Ic.Book, if (query.isEmpty()) "Noch keine Lesezeichen. Im Menü legst du mit dem Stern welche an." else "Nichts gefunden")
    LazyColumn(Modifier.fillMaxSize()) {
        var n = 0
        list.groupBy { it.getString("folder") }.forEach { (folder, marks) ->
            val first = n
            n += marks.size
            if (folder.isNotEmpty()) item("#$folder") { Label(folder) }
            itemsIndexed(marks, key = { _, v -> v.getString("url") }) { i, v ->
                val url = v.getString("url")
                Item(v.getString("title").ifEmpty { hostOf(url) }, url, { Avatar(hostOf(url), 40.dp, 14.dp) }, Modifier.animateItem().enter(first + i), { browser.go(url) }) {
                    RoundButton(Ic.Trash, "Löschen", size = 38.dp, tint = LocalPalette.current.dim) { scope.launch { Native.call("bookmark_toggle", "url" to url); items = items?.minus(v) } }
                }
            }
        }
    }
}

// ---------- Tresor ----------

@Composable
fun ColumnScope.VaultView(browser: Browser) {
    var state by remember { mutableStateOf<JSONObject?>(null) }
    var editing by remember { mutableStateOf<JSONObject?>(null) }
    var opened by remember { mutableStateOf(false) }
    var changing by remember { mutableStateOf(false) }
    LaunchedEffect(browser.vaultUnlocked) {
        state = (Native.call("vault_state") as JSONObject).also { browser.vaultUnlocked = it.getBoolean("unlocked") }
        if (browser.vaultUnlocked) opened = true else { editing = null; changing = false }
    }
    val s = state ?: return
    val edit = editing
    when {
        // Wer gerade selbst gesperrt hat, soll nicht sofort wieder nach dem Finger gefragt werden.
        !browser.vaultUnlocked || !s.getBoolean("unlocked") -> VaultGate(browser, s.getBoolean("exists"), !opened)
        edit != null -> LoginEditor(browser, edit) { editing = null }
        changing -> MasterEditor(browser) { changing = false }
        else -> VaultList(browser, { changing = true }) { editing = it }
    }
}

/** Führt eine Tresor-Aktion aus; er kann sich jederzeit sperren, was hier eine Meldung statt eines Absturzes ist. */
private fun CoroutineScope.attempt(browser: Browser, action: suspend () -> Unit) = launch {
    try { action() } catch (e: CoreError) { browser.toast(e.message ?: "Fehler") }
}

@Composable
private fun VaultGate(browser: Browser, exists: Boolean, ask: Boolean) {
    val p = LocalPalette.current
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    var first by remember { mutableStateOf("") }
    var second by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var strength by remember { mutableIntStateOf(-1) }
    val shake = remember { Animatable(0f) }
    val quick = exists && (browser.settings["biometric"] as? String).orEmpty().isNotEmpty() && Biometric.available(browser.activity)
    suspend fun fail(text: String) {
        error = text
        haptic.performHapticFeedback(HapticFeedbackType.Reject)
        for (x in listOf(18f, -14f, 9f, -5f, 0f)) shake.animateTo(x, androidx.compose.animation.core.tween(55))
    }
    fun submit() {
        if (busy) return
        scope.launch {
            if (!exists && first != second) return@launch fail("Die Passwörter stimmen nicht überein")
            busy = true
            try {
                Native.call(if (exists) "vault_unlock" else "vault_create", "password" to first)
                browser.onUnlocked()
            } catch (e: CoreError) {
                busy = false
                fail(e.message ?: "Fehler")
            }
            busy = false
        }
    }
    suspend fun biometric() { if (browser.activity.unlockWithBiometric()) browser.onUnlocked() }
    LaunchedEffect(Unit) { if (quick && ask) biometric() }
    LaunchedEffect(first) { if (!exists) strength = if (first.isEmpty()) -1 else (Native.call("password_strength", "password" to first) as Number).toInt() }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).graphicsLayer { translationX = shake.value * density }, Arrangement.spacedBy(14.dp)) {
        Title(if (exists) "Tresor entsperren" else "Tresor einrichten")
        if (!exists) Text(
            "Deine Passwörter bleiben auf diesem Gerät, verschlüsselt mit deinem Master-Passwort (Argon2id + XChaCha20-Poly1305). Es lässt sich nicht zurücksetzen – merk es dir gut.",
            Modifier.padding(horizontal = 6.dp), color = p.dim, lineHeight = 21.sp,
        )
        val next = KeyboardOptions(imeAction = if (exists) ImeAction.Done else ImeAction.Next)
        Field(first, { first = it; error = null }, "Master-Passwort", icon = Ic.Lock, secret = true, keyboard = next, onDone = if (exists) ::submit else null)
        if (!exists) {
            Meter(strength)
            Field(second, { second = it; error = null }, "Master-Passwort wiederholen", icon = Ic.Lock, secret = true, keyboard = KeyboardOptions(imeAction = ImeAction.Done), onDone = ::submit)
        }
        error?.let { Text(it, Modifier.padding(horizontal = 6.dp), color = p.bad, fontWeight = FontWeight.Medium) }
        GlassButton(if (busy) "Einen Moment …" else if (exists) "Entsperren" else "Tresor anlegen", Modifier.fillMaxWidth(), primary = true, enabled = !busy && first.isNotEmpty(), onClick = ::submit)
        if (quick) Row(Modifier.fillMaxWidth(), Arrangement.Center) { RoundButton(Ic.Finger, "Mit Fingerabdruck entsperren", size = 72.dp, tint = Hot[1]) { scope.launch { biometric() } } }
    }
}

@Composable
private fun VaultList(browser: Browser, change: () -> Unit, edit: (JSONObject) -> Unit) {
    val p = LocalPalette.current
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var all by remember { mutableStateOf<List<JSONObject>?>(null) }
    var audit by remember { mutableStateOf(emptyMap<String, JSONObject>()) }
    var quick by remember { mutableStateOf((browser.settings["biometric"] as? String).orEmpty().isNotEmpty()) }
    LaunchedEffect(Unit) {
        attempt(browser) {
            all = Native.list("vault_list")
            audit = Native.list("vault_audit").associateBy { it.getString("id") }
        }
    }
    Title("Passwörter") {
        RoundButton(Ic.Lock, "Tresor sperren") { browser.lockVault() }
        GlassButton("Neu", primary = true) {
            scope.launch { edit(JSONObject().put("url", if (browser.current.url.startsWith("http")) "https://" + hostOf(browser.current.url) else "").put("password", Native.call("password_generate"))) }
        }
    }
    Field(query, { query = it }, "Passwörter durchsuchen", icon = Ic.Search)
    val list = (all ?: return).filter { (it.getString("url") + it.getString("username") + it.getString("title")).contains(query, true) }
    LazyColumn(Modifier.fillMaxSize()) {
        if (query.isEmpty() && Biometric.available(browser.activity)) item("quick") {
            Item("Fingerabdruck oder Gesicht", "Tresor ohne Master-Passwort öffnen", { IconLead(Ic.Finger) }) {
                Toggle(quick, "Mit Fingerabdruck oder Gesicht öffnen") { on -> if (on) scope.launch { quick = browser.activity.enableBiometric() } else { quick = false; browser.activity.forgetBiometric() } }
            }
        }
        if (list.isEmpty()) item("empty") {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
                Empty(Ic.Key, if (query.isEmpty()) "Noch keine Passwörter. Hol sie aus deinem alten Browser oder lege eins an." else "Nichts gefunden")
                if (query.isEmpty()) GlassButton("Passwörter übernehmen", primary = true) { browser.sheet = Sheet.Import }
            }
        }
        itemsIndexed(list, key = { _, l -> l.getString("id") }) { i, l ->
            val id = l.getString("id")
            val site = hostOf(l.getString("url")).ifEmpty { l.getString("title") }
            val a = audit[id]
            Item(site, l.getString("username").ifEmpty { "(ohne Benutzername)" }, { Avatar(site, 40.dp, 14.dp) }, Modifier.animateItem().enter(i), { scope.attempt(browser) { edit(Native.call("vault_get", "id" to id) as JSONObject) } }) {
                if (a?.optBoolean("weak") == true) Text("Schwach", color = p.bad, fontSize = 12.sp) else if (a?.optBoolean("reused") == true) Text("Mehrfach", color = p.bad, fontSize = 12.sp)
                RoundButton(Ic.Copy, "Passwort kopieren", size = 40.dp, tint = p.dim) { scope.attempt(browser) { browser.activity.copySecret((Native.call("vault_get", "id" to id) as JSONObject).getString("password")) } }
            }
        }
        if (query.isEmpty()) item("master") { Item("Master-Passwort ändern", null, { IconLead(Ic.Lock) }, onClick = change) }
    }
}

@Composable
private fun MasterEditor(browser: Browser, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    var old by remember { mutableStateOf("") }
    var first by remember { mutableStateOf("") }
    var second by remember { mutableStateOf("") }
    var strength by remember { mutableIntStateOf(-1) }
    var busy by remember { mutableStateOf(false) }
    LaunchedEffect(first) { strength = if (first.isEmpty()) -1 else (Native.call("password_strength", "password" to first) as Number).toInt() }
    androidx.activity.compose.BackHandler(onBack = done)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
        Title("Master-Passwort ändern")
        val next = KeyboardOptions(imeAction = ImeAction.Next)
        Field(old, { old = it }, "Bisheriges Master-Passwort", icon = Ic.Lock, secret = true, keyboard = next)
        Field(first, { first = it }, "Neues Master-Passwort", icon = Ic.Lock, secret = true, keyboard = next)
        Meter(strength)
        Field(second, { second = it }, "Neues Master-Passwort wiederholen", icon = Ic.Lock, secret = true, keyboard = KeyboardOptions(imeAction = ImeAction.Done))
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp, Alignment.End)) {
            GlassButton("Zurück", onClick = done)
            GlassButton(if (busy) "Einen Moment …" else "Ändern", primary = true, enabled = !busy && old.isNotEmpty() && first.isNotEmpty()) {
                if (first != second) return@GlassButton browser.toast("Die neuen Passwörter stimmen nicht überein")
                busy = true
                scope.attempt(browser) {
                    try { Native.call("vault_change", "old" to old, "new" to first) } finally { busy = false }
                    browser.toast("Master-Passwort geändert")
                    done()
                }
            }
        }
    }
}

@Composable
private fun LoginEditor(browser: Browser, login: JSONObject, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    val id = login.optString("id")
    var url by remember { mutableStateOf(login.optString("url")) }
    var user by remember { mutableStateOf(login.optString("username")) }
    var pass by remember { mutableStateOf(login.optString("password")) }
    var note by remember { mutableStateOf(login.optString("note")) }
    var strength by remember { mutableIntStateOf(-1) }
    LaunchedEffect(pass) { strength = if (pass.isEmpty()) -1 else (Native.call("password_strength", "password" to pass) as Number).toInt() }
    androidx.activity.compose.BackHandler(onBack = done)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
        Title(if (id.isEmpty()) "Neues Login" else "Login bearbeiten")
        Field(url, { url = it }, "Adresse, z. B. beispiel.de", keyboard = KeyboardOptions(keyboardType = KeyboardType.Uri))
        Field(user, { user = it }, "Benutzername oder E-Mail", keyboard = KeyboardOptions(keyboardType = KeyboardType.Email))
        Field(pass, { pass = it }, "Passwort", secret = true) { RoundButton(Ic.Dice, "Sicheres Passwort erzeugen", tint = Hot[1]) { scope.launch { pass = Native.call("password_generate") as String } } }
        Meter(strength)
        Field(note, { note = it }, "Notiz")
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
            if (id.isNotEmpty()) ConfirmButton("Löschen") { scope.attempt(browser) { Native.call("vault_delete", "id" to id); done() } }
            Spacer(Modifier.weight(1f))
            GlassButton("Zurück", onClick = done)
            GlassButton("Speichern", primary = true, enabled = pass.isNotEmpty()) {
                scope.attempt(browser) {
                    val next = JSONObject(login.toString()).put("url", if (url.isEmpty() || "://" in url) url else "https://$url").put("username", user).put("password", pass).put("note", note)
                    Native.call("vault_save", "login" to next)
                    done()
                }
            }
        }
    }
}

// ---------- Import ----------

private val STEPS = listOf(
    "Google Chrome" to "Passwörter: ⋮ → Einstellungen → Google Passwortmanager → Einstellungen (Zahnrad) → Passwörter exportieren. Verlauf und Lesezeichen: takeout.google.com öffnen, nur „Chrome“ auswählen und die ZIP-Datei herunterladen.",
    "Brave" to "Passwörter: ⋮ → Einstellungen → Passwörter → ⋮ → Passwörter exportieren. Lesezeichen: Lesezeichen → ⋮ → Exportieren.",
    "Microsoft Edge" to "Passwörter: Menü → Einstellungen → Passwörter → ⋮ → Passwörter exportieren. Lesezeichen am PC unter edge://favorites → ⋯ → Exportieren.",
    "Firefox" to "Am PC: about:logins → ⋯ → Passwörter exportieren; Lesezeichen → Verwalten → Importieren und Sichern → Nach HTML exportieren. Den ganzen Verlauf enthält die Datei places.sqlite im Profilordner.",
    "Samsung Internet, Opera, Vivaldi" to "Passwörter in den Einstellungen als CSV-Datei exportieren, Lesezeichen als HTML-Datei.",
)

@Composable
fun ImportView(browser: Browser) = Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
    val p = LocalPalette.current
    Title("Übernehmen")
    Text("Hol Passwörter, Verlauf und Lesezeichen aus deinem alten Browser. Datei dort exportieren, hier auswählen – das Format wird automatisch erkannt.", Modifier.padding(horizontal = 6.dp), color = p.dim, lineHeight = 21.sp)
    GlassButton(if (browser.importing) "Importiere …" else "Datei auswählen", Modifier.fillMaxWidth().padding(top = 8.dp), primary = true, enabled = !browser.importing) { browser.activity.pickImport() }
    Text("CSV · HTML · Google-Takeout (ZIP oder JSON) · places.sqlite", Modifier.padding(horizontal = 6.dp), color = p.faint, fontSize = 12.sp)
    if (browser.leftover != null) Column(Modifier.fillMaxWidth().padding(top = 8.dp).pane(22.dp).padding(16.dp), Arrangement.spacedBy(12.dp)) {
        Text("Die importierte Datei enthält deine Passwörter unverschlüsselt.", lineHeight = 21.sp)
        GlassButton("Datei jetzt löschen", Modifier.fillMaxWidth(), danger = true) { browser.activity.deleteLeftover() }
    }
    Label("So geht der Export")
    STEPS.forEachIndexed { i, (name, how) ->
        var open by remember { mutableStateOf(false) }
        val turn by animateFloatAsState(if (open) 180f else 0f, bouncy(), label = "turn")
        Column(Modifier.fillMaxWidth().enter(i).pane(22.dp).padding(horizontal = 8.dp)) {
            Item(name, null, { Avatar(name, 36.dp, 13.dp) }, onClick = { open = !open }) { Glyph(Ic.Expand, null, Modifier.graphicsLayer { rotationZ = turn }, tint = p.dim, size = 18.dp) }
            androidx.compose.animation.AnimatedVisibility(open) { Text(how, Modifier.padding(6.dp, 0.dp, 6.dp, 14.dp), color = p.dim, fontSize = 14.sp, lineHeight = 20.sp) }
        }
    }
    Text("Android erlaubt keiner App, die Daten eines anderen Browsers direkt zu lesen. Deshalb der Weg über eine Datei.", Modifier.padding(6.dp, 8.dp), color = p.faint, fontSize = 12.5.sp, lineHeight = 18.sp)
}

// ---------- Einstellungen ----------

@Composable
private fun Switch(browser: Browser, key: String, default: Boolean, title: String, text: String, icon: Ic) {
    val on = browser.flag(key, default)
    Item(title, text, { IconLead(icon) }, onClick = { browser.set(key, !on) }) { Toggle(on, title) { browser.set(key, it) } }
}

/** Auswahl, die bei jedem Antippen zum nächsten Wert springt. */
@Composable
private fun Choice(browser: Browser, key: String, default: String, title: String, icon: Ic, options: List<Pair<String, String>>) {
    val now = browser.settings[key] as? String ?: default
    val i = options.indexOfFirst { it.first == now }
    val next = { if (options.isNotEmpty()) browser.set(key, options[(i + 1) % options.size].first) }
    Item(title, null, { IconLead(icon) }, onClick = next) { GlassButton(options.getOrNull(i)?.second ?: "…", onClick = next) }
}

@Composable
fun SettingsView(browser: Browser) = Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
    val p = LocalPalette.current
    val scope = rememberCoroutineScope()
    var engines by remember { mutableStateOf(emptyList<Pair<String, String>>()) }
    var info by remember { mutableStateOf<JSONObject?>(null) }
    var updating by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        engines = Native.list("engines").map { it.getString("id") to it.getString("name") }
        info = Native.call("filters_info") as JSONObject
    }
    Title("Einstellungen")
    Label("Allgemein")
    // Nach dem Festlegen erscheint eine Meldung; dann neu nachsehen.
    val isDefault = remember(browser.notice) { browser.activity.isDefault() }
    if (!isDefault) Item("Standardbrowser", "Links aus anderen Apps hier öffnen", { IconLead(Ic.Home) }) { GlassButton("Festlegen", primary = true) { browser.activity.becomeDefault() } }
    Choice(browser, "engine", "duckduckgo", "Suchmaschine", Ic.Search, engines)
    Choice(browser, "theme", "dark", "Aussehen", Ic.Eye, listOf("dark" to "Dunkel", "light" to "Hell", "auto" to "System"))
    Switch(browser, "immersive", false, "Statusleiste ausblenden", "Webseiten nutzen auch die oberste Zeile", Ic.Desktop)
    Switch(browser, "bar_top", false, "Leiste oben", "Geht auch: Leiste gedrückt halten und ziehen", Ic.Menu)
    Switch(browser, "restore", true, "Tabs wiederherstellen", "Weitermachen, wo du aufgehört hast", Ic.Reload)
    Switch(browser, "suggestions", true, "Suchvorschläge", "Sendet Eingaben beim Tippen an die Suchmaschine", Ic.Search)
    Label("Schutz")
    Switch(browser, "adblock", true, "Werbung und Tracker blockieren", "${NumberFormat.getInstance(Locale.GERMANY).format(browser.blockedTotal)} Anfragen bisher blockiert", Ic.Shield)
    Switch(browser, "popups", true, "Pop-ups blockieren", "Fenster, die ohne Tippen aufgehen, werden verworfen", Ic.Close)
    val updated = info?.optLong("updated") ?: 0
    Item("${info?.optJSONArray("lists")?.length() ?: 0} Filterlisten", if (updated > 0) "Stand: " + local(updated).format(STAMP) else "Mitgelieferter Stand", { IconLead(Ic.Down) }) {
        GlassButton(if (updating) "Lädt …" else "Aktualisieren", enabled = !updating) {
            updating = true
            scope.launch {
                runCatching { Native.call("filters_update") as JSONObject }.onSuccess { info = it; browser.toast("Filterlisten sind aktuell") }.onFailure { browser.toast("Aktualisieren fehlgeschlagen") }
                updating = false
            }
        }
    }
    Item("Browserdaten löschen", "Cookies, Cache und angemeldete Sitzungen", { IconLead(Ic.Trash) }) { ConfirmButton("Löschen") { browser.activity.clearData() } }
    Text("Oxide ${BuildConfig.VERSION_NAME} · Werbeblocker: Braves adblock-rust mit uBlock-Origin-Regeln · GPL-3.0", Modifier.padding(6.dp, 18.dp), color = p.faint, fontSize = 12.sp, lineHeight = 17.sp)
}
