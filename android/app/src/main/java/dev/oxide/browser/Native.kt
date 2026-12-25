package dev.oxide.browser

import android.content.Context
import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** Fehler aus dem Rust-Kern; [code] ist maschinenlesbar, [message] für Menschen. */
class CoreError(val code: String) : Exception(
    when (code) {
        "wrong_password" -> "Falsches Master-Passwort"
        "password_too_short" -> "Mindestens 8 Zeichen verwenden"
        "password_weak" -> "Dieses Master-Passwort ist zu leicht zu erraten"
        "too_many_attempts" -> "Zu viele Versuche, bitte kurz warten"
        "vault_locked" -> "Der Tresor ist gesperrt"
        "vault_missing" -> "Es gibt noch keinen Tresor"
        "wrong_key" -> "Schnelles Entsperren passt nicht mehr zu diesem Tresor"
        "corrupt" -> "Die Tresordaten sind beschädigt"
        "file_too_large" -> "Die Datei ist zu groß"
        "unknown_format" -> "Dieses Dateiformat kenne ich nicht"
        "nothing_found" -> "In der Datei war nichts zum Importieren"
        "wrong_site" -> "Dieses Login gehört zu einer anderen Seite"
        else -> code
    },
)

/** Zugang zum Rust-Kern (crates/android). */
object Native {
    init {
        System.loadLibrary("oxide")
    }

    private external fun open(dir: String): String
    private external fun rawCall(method: String, args: String): String
    private external fun rawFill(id: String, page: String, auto: Boolean): String
    private external fun rawImport(fd: Int): String

    /** Siehe `check` in crates/android/src/lib.rs für das Antwortformat. */
    external fun check(url: String, page: String, referer: String, accept: String, dest: String, method: String): ByteArray?
    external fun pageScript(url: String): String
    external fun genericCss(query: String): String
    external fun formsScript(): String
    external fun activeOn(url: String): Boolean

    fun start(context: Context) {
        unwrap(open(context.filesDir.resolve("core").path))
    }

    private fun unwrap(raw: String): Any? {
        val o = JSONObject(raw)
        if (o.has("err")) throw CoreError(o.getString("err"))
        return o.opt("ok").takeIf { it != JSONObject.NULL }
    }

    /** Blockierender Aufruf; nur für schnelle Methoden auf dem Hauptthread verwenden. */
    fun now(method: String, vararg args: Pair<String, Any?>): Any? = unwrap(rawCall(method, JSONObject(args.toMap()).toString()))

    suspend fun call(method: String, vararg args: Pair<String, Any?>): Any? = withContext(Dispatchers.IO) { now(method, *args) }

    suspend fun list(method: String, vararg args: Pair<String, Any?>): List<JSONObject> = (call(method, *args) as JSONArray).objects()

    fun fillScript(id: String, page: String, auto: Boolean): String = unwrap(rawFill(id, page, auto)) as String

    suspend fun import(context: Context, uri: Uri): JSONObject = withContext(Dispatchers.IO) {
        val fd = context.contentResolver.openFileDescriptor(uri, "r") ?: throw CoreError("nothing_found")
        unwrap(rawImport(fd.detachFd())) as JSONObject
    }
}

fun JSONArray.objects(): List<JSONObject> = List(length()) { getJSONObject(it) }
