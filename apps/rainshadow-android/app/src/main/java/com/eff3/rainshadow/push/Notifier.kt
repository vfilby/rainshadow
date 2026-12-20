// Showing notifications (SPEC §8.9): the same shapes as the iOS Notification Service
// Extension. A preview that opened and checked out against its roster is an entry of its
// own, grouped by conversation; content-free wake-ups fold into one entry that counts them.
// Both say nothing a relay could have put there: the generic text, or names from the roster.
package com.eff3.rainshadow.push

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.eff3.rainshadow.MainActivity
import com.eff3.rainshadow.R
import com.eff3.rainshadow.core.Platform
import kotlinx.serialization.Serializable

/** What `Native.openPreview` answers: names from the roster, text from the sender. */
@Serializable
data class PreviewOut(
    val network: String,
    val channel: String? = null,
    val sender: String,
    val text: String? = null,
    val invite: Boolean = false,
)

object Notifier {
    const val CHANNEL = "messages"
    /** The one folded entry. Preview entries get IDs above this. */
    private const val ACTIVITY_ID = 1
    const val BODY_ACTIVITY = "New activity"
    const val PAUSED_LINE = "More messages are waiting. Notifications paused for a minute."

    private val app get() = Platform.app

    fun ensureChannel() {
        if (Build.VERSION.SDK_INT < 26) return
        val nm = app.getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL) != null) return
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "Messages", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "Messages, mentions and invitations"
                // What the lock screen shows is the user's choice in Settings (the preview
                // tier); Android's own lock-screen visibility stays at the system default.
            },
        )
    }

    /** Android 13+ needs the runtime permission; before that, notifications are allowed unless blocked. */
    fun allowed(): Boolean =
        (Build.VERSION.SDK_INT < 33 || ContextCompat.checkSelfPermission(app, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) &&
            NotificationManagerCompat.from(app).areNotificationsEnabled()

    private fun openApp(): PendingIntent {
        val i = Intent(app, MainActivity::class.java).apply { flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP }
        return PendingIntent.getActivity(app, 0, i, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun base(): NotificationCompat.Builder = NotificationCompat.Builder(app, CHANNEL)
        .setSmallIcon(R.drawable.ic_notification)
        .setContentIntent(openApp())
        .setAutoCancel(true)
        .setPriority(NotificationCompat.PRIORITY_HIGH)
        .setCategory(NotificationCompat.CATEGORY_MESSAGE)
        .setDefaults(NotificationCompat.DEFAULT_ALL)

    /** One entry per message, threaded by conversation (what the iOS extension does). */
    fun showPreview(p: PreviewOut, paused: Boolean) {
        if (!allowed()) return
        ensureChannel()
        val thread = "rainshadow.${p.network}.${p.channel ?: p.sender}"
        val (title, sub, body) = when {
            p.invite -> Triple("Invitation", p.network, p.channel?.let { "${p.sender} invited you to $it" } ?: "${p.sender} wants to talk")
            p.channel != null -> Triple(p.channel, p.network, p.text?.let { "${p.sender}: $it" } ?: "${p.sender} wrote")
            else -> Triple(p.sender, p.network, p.text ?: "Sent you a message")
        }
        val text = if (paused) "$body\n$PAUSED_LINE" else body
        val n = base()
            .setContentTitle(title)
            .setSubText(sub)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setGroup(thread)
            .build()
        val id = (System.nanoTime() and 0x3fffffff).toInt().coerceAtLeast(ACTIVITY_ID + 1)
        NotificationManagerCompat.from(app).notify(id, n)
    }

    /** The folded entry: "New activity", or how many since the app was last opened. */
    fun showActivity(total: Int, paused: Boolean) {
        if (!allowed()) return
        ensureChannel()
        val body = if (total > 1) "$total new messages" else BODY_ACTIVITY
        val text = if (paused) "$body\n$PAUSED_LINE" else body
        val n = base()
            .setContentTitle("rainshadow")
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setOnlyAlertOnce(false)
            .build()
        NotificationManagerCompat.from(app).notify(ACTIVITY_ID, n)
    }

    /** On unlock: whatever was delivered has been seen. */
    fun clearAll() {
        NotificationManagerCompat.from(app).cancelAll()
    }
}
