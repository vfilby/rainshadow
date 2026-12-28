// Android-side hardening around the core's own encryption at rest.
package com.eff3.rainshadow.core

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import androidx.core.content.FileProvider
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

object Platform {
    lateinit var app: Context
        private set

    fun init(context: Context) {
        app = context.applicationContext
    }

    /**
     * `no_backup/rainshadow` in the app's private storage: never in a backup or a
     * phone-to-phone transfer (restored MLS state would fork the group and break forward
     * secrecy), readable by this app only, and on Android 7+ file-based encrypted with the
     * user's screen lock on top of the core's own encryption.
     */
    fun dataDir(): File = File(app.noBackupFilesDir, "rainshadow").apply {
        mkdirs()
        setReadable(false, false); setReadable(true, true)
        setWritable(false, false); setWritable(true, true)
        setExecutable(false, false); setExecutable(true, true)
    }

    private val main = Handler(Looper.getMainLooper())
    private var secretClip: ClipData? = null
    private var clipChanged = false

    private fun clipboard() = app.getSystemService(ClipboardManager::class.java)

    private fun clip(text: String): ClipData = ClipData.newPlainText("rainshadow", text).apply {
        // Keyboards and the clipboard preview don't show sensitive clips (Android 13+).
        description.extras = PersistableBundle().apply {
            putBoolean(if (Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE", true)
        }
    }

    /**
     * Copy a secret (an invite or device link): marked sensitive, and cleared after two minutes
     * unless something else was copied meanwhile.
     */
    fun copySecret(text: String) {
        val cm = clipboard() ?: return
        val c = clip(text)
        cm.setPrimaryClip(c)
        secretClip = c
        clipChanged = false
        cm.addPrimaryClipChangedListener(object : ClipboardManager.OnPrimaryClipChangedListener {
            override fun onPrimaryClipChanged() {
                if (cm.primaryClipDescription?.label != "rainshadow") clipChanged = true
                cm.removePrimaryClipChangedListener(this)
            }
        })
        main.postDelayed({
            if (secretClip === c && !clipChanged) {
                if (Build.VERSION.SDK_INT >= 28) cm.clearPrimaryClip() else cm.setPrimaryClip(ClipData.newPlainText("", ""))
                secretClip = null
            }
        }, 120_000)
    }

    /** Ordinary copy (message text, fingerprints): still kept out of clipboard previews. */
    fun copy(text: String) {
        clipboard()?.setPrimaryClip(clip(text))
    }

    /** Read the clipboard: only ever from a tap on Paste. */
    fun paste(): String? = clipboard()?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(app)?.toString()

    private fun exportsDir() = File(app.cacheDir, "exports")

    /**
     * A file handed to another app (Share): a private temp copy, behind a FileProvider URI
     * the receiving app gets read access to. [cleanExports] removes it on lock and launch.
     */
    fun exportFile(name: String, data: ByteArray): Uri {
        val dir = exportsDir().apply { mkdirs() }
        val safe = name.replace('/', '_').replace(':', '_').replace('\\', '_').trim().ifEmpty { "file" }
        val f = File(dir, safe)
        f.writeBytes(data)
        return FileProvider.getUriForFile(app, "${app.packageName}.exports", f)
    }

    fun cleanExports() {
        exportsDir().deleteRecursively()
    }

    val prefs get() = app.getSharedPreferences("settings", Context.MODE_PRIVATE)
}

/** Small display helpers shared by screens. */
object Fmt {
    private val zone get() = ZoneId.systemDefault()

    fun size(n: Long): String = android.text.format.Formatter.formatShortFileSize(Platform.app, n)

    fun time(i: Instant): String = DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT).withZone(zone).format(i)

    private val bestPatterns = HashMap<String, String>()

    /** A message row's stamp: the time for today, "Dec 26, 14:02" before, the year if not this one. */
    fun lineTime(i: Instant, now: Instant = Instant.now()): String {
        val locale = java.util.Locale.getDefault()
        return LineTime.format(i, now, zone, locale) { skeleton ->
            synchronized(bestPatterns) {
                bestPatterns.getOrPut("$locale $skeleton") { android.text.format.DateFormat.getBestDateTimePattern(locale, skeleton) }
            }
        }
    }

    fun dateTime(ms: Long): String =
        DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT).withZone(zone).format(Instant.ofEpochMilli(ms))

    fun dayOf(i: Instant): LocalDate = i.atZone(zone).toLocalDate()

    fun day(i: Instant): String {
        val d = dayOf(i)
        val today = LocalDate.now(zone)
        return when (d) {
            today -> "Today"
            today.minusDays(1) -> "Yesterday"
            else -> DateTimeFormatter.ofPattern("EEEE d MMMM").format(d)
        }
    }

    fun ago(ms: Long): String =
        android.text.format.DateUtils.getRelativeTimeSpanString(ms, System.currentTimeMillis(), android.text.format.DateUtils.MINUTE_IN_MILLIS).toString()

    /** Host of a server URL, for banners. */
    fun host(url: String): String = runCatching { Uri.parse(url).host }.getOrNull() ?: url

    /** `X.Y.Z` as numbers (a leading `v` and any tail ignored); null when it isn't a version. */
    fun version(v: String?): List<Int>? =
        Regex("""^v?(\d+)\.(\d+)\.(\d+)""").find(v?.trim() ?: return null)?.groupValues?.drop(1)?.map { it.toInt() }

    /** Is `candidate` a newer release than `current`? False when either isn't a version. */
    fun isNewer(candidate: String?, current: String?): Boolean {
        val a = version(candidate) ?: return false
        val b = version(current) ?: return false
        for (i in 0..2) if (a[i] != b[i]) return a[i] > b[i]
        return false
    }
}
