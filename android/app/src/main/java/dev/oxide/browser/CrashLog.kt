package dev.oxide.browser

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import android.webkit.WebView
import java.io.File
import java.io.InputStream
import java.util.Date

/**
 * Merkt sich, warum Oxide zuletzt abgestürzt ist. Der Bericht bleibt auf dem Gerät, bis der Nutzer ihn
 * selbst weitergibt. Er enthält nur Funktionsnamen, keine Speicherinhalte, Adressen oder Eingaben.
 */
object CrashLog {
    private fun file(context: Context) = File(context.filesDir, "absturz.txt")

    fun install(context: Context) {
        val next = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            runCatching { file(context).writeText("Faden ${thread.name}\n" + describe(error)) }
            next?.uncaughtException(thread, error)
        }
    }

    /** Ohne Fehlermeldungen: Darin könnten besuchte Adressen stehen. */
    private fun describe(error: Throwable): String = generateSequence(error) { it.cause }.take(4).joinToString("\nUrsache: ") { e ->
        e.javaClass.name + e.stackTrace.take(30).joinToString("") { "\n  $it" }
    }

    /** Bericht über einen Absturz seit dem letzten Aufruf, sonst `null`. */
    fun take(context: Context): String? {
        val java = file(context).takeIf { it.exists() }?.let { f -> runCatching { f.readText() }.getOrNull().also { f.delete() } }
        val native = if (java == null && Build.VERSION.SDK_INT >= 31) native(context) else null
        val cause = java ?: native ?: return null
        val engine = WebView.getCurrentWebViewPackage()?.versionName
        return "Oxide ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}) · ${Build.MODEL} · Android ${Build.VERSION.RELEASE} · WebView $engine\n$cause"
    }

    private fun native(context: Context): String? {
        val prefs = context.getSharedPreferences("absturz", Context.MODE_PRIVATE)
        val seen = prefs.getLong("bis", 0)
        val exits = runCatching { context.getSystemService(ActivityManager::class.java).getHistoricalProcessExitReasons(null, 0, 5) }.getOrNull().orEmpty()
        val last = exits.firstOrNull { it.processName == context.packageName } ?: return null
        if (last.timestamp <= seen) return null
        prefs.edit().putLong("bis", last.timestamp).apply()
        return when (last.reason) {
            ApplicationExitInfo.REASON_CRASH_NATIVE -> "Nativer Absturz ${Date(last.timestamp)}\n" + runCatching { last.traceInputStream?.use(::tombstone) }.getOrNull().orEmpty()
            ApplicationExitInfo.REASON_ANR -> "Hängt ${Date(last.timestamp)}\n" + runCatching {
                last.traceInputStream?.bufferedReader()?.useLines { l -> l.dropWhile { !it.startsWith("\"main\"") }.takeWhile { it.isNotBlank() }.take(40).joinToString("\n") }
            }.getOrNull().orEmpty()
            else -> null
        }
    }

    /** Liest Signal, Abbruchmeldung und Aufrufliste des abgestürzten Fadens aus Androids `tombstone.proto`. */
    private fun tombstone(input: InputStream): String {
        val root = Proto(input.readBytes())
        val tid = root.number(6)
        val signal = root.message(10)
        val thread = root.messages(16).firstOrNull { it.number(1) == tid }?.message(2)
        val frames = thread?.messages(4).orEmpty().take(32).joinToString("\n") {
            "  ${it.text(6).substringAfterLast('/')} ${it.text(4)}+${it.number(5)} @${it.number(1).toString(16)}"
        }
        return "${signal?.text(2)} ${signal?.text(4)} in ${thread?.text(2)}\n${root.text(14).take(300)}\n$frames"
    }

    /** Gerade genug Protobuf, um Felder nach Nummer zu lesen. */
    private class Proto(private val data: ByteArray) {
        private val fields = mutableListOf<Pair<Int, Any>>()

        init {
            var at = 0
            fun varint(): Long {
                var value = 0L
                var shift = 0
                while (true) {
                    val b = data[at++].toInt()
                    value = value or ((b and 0x7f).toLong() shl shift)
                    if (b >= 0) return value
                    shift += 7
                }
            }
            while (at < data.size) {
                val key = varint().toInt()
                when (key and 7) {
                    0 -> fields += (key ushr 3) to varint()
                    1 -> at += 8
                    2 -> {
                        val size = varint().toInt()
                        fields += (key ushr 3) to data.copyOfRange(at, at + size)
                        at += size
                    }
                    5 -> at += 4
                    else -> break
                }
            }
        }

        fun number(id: Int) = fields.firstOrNull { it.first == id }?.second as? Long ?: 0L
        fun text(id: Int) = (fields.firstOrNull { it.first == id }?.second as? ByteArray)?.decodeToString().orEmpty()
        fun messages(id: Int) = fields.filter { it.first == id }.mapNotNull { (it.second as? ByteArray)?.let(::Proto) }
        fun message(id: Int) = messages(id).firstOrNull()
    }
}
