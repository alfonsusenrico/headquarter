package com.alfonsusenrico.headquarter

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.content.ContextCompat
import uniffi.hq_mobile.PhoneAlert
import java.util.concurrent.ConcurrentHashMap

/**
 * Posts, updates, and cancels Headquarter notifications on Android (add-phone-notifications D4).
 * Never persists notification text or logs session titles or identifiers.
 */
object AlertNotifier {
    const val CHANNEL_ALERTS = "hq_alerts"
    const val CHANNEL_STATUS = "hq_background_status"
    const val STATUS_NOTIFICATION_ID = 1001
    const val ALERT_NOTIFICATION_ID = 1
    const val EXTRA_COMPUTER_ID = "computer_id"
    const val EXTRA_SESSION_ID = "session_id"

    private val postedByComputer = ConcurrentHashMap<String, MutableSet<String>>()

    fun sessionTag(
        computerId: String,
        sessionId: String,
    ): String = "$computerId:$sessionId"

    fun redactedBody(): String = "A session needs your attention"

    fun statusTitle(computerName: String?): String =
        if (computerName.isNullOrBlank()) "Watching computer" else "Watching $computerName"

    fun shouldWatchInBackground(
        notificationsEnabled: Boolean,
        hasPermission: Boolean,
        isLastDevice: Boolean,
        isLocked: Boolean,
        hasComputer: Boolean,
    ): Boolean = notificationsEnabled && hasPermission && isLastDevice && !isLocked && hasComputer

    fun ensureChannels(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        // Respects Do Not Disturb by default (never requests bypass).
        val alerts =
            NotificationChannel(
                CHANNEL_ALERTS,
                "Session alerts",
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = "Alerts when an agent needs you, replies, or cannot start"
            }
        val status =
            NotificationChannel(
                CHANNEL_STATUS,
                "Background connection",
                NotificationManager.IMPORTANCE_MIN,
            ).apply {
                description = "Quiet status shown while watching for alerts after using this phone"
                setShowBadge(false)
                setSound(null, null)
                enableVibration(false)
            }
        manager.createNotificationChannel(alerts)
        manager.createNotificationChannel(status)
    }

    fun hasPermission(context: Context): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        if (!manager.areNotificationsEnabled()) return false
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
    }

    fun buildStatusNotification(
        context: Context,
        computerName: String?,
    ): Notification {
        ensureChannels(context)
        val openIntent =
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
        val openPending =
            PendingIntent.getActivity(
                context,
                STATUS_NOTIFICATION_ID,
                openIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        val pauseIntent =
            Intent(context, AlertService::class.java).apply {
                action = AlertService.ACTION_PAUSE
            }
        val pausePending =
            PendingIntent.getService(
                context,
                STATUS_NOTIFICATION_ID + 1,
                pauseIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        val pauseAction =
            Notification.Action
                .Builder(null, "Pause", pausePending)
                .build()
        return Notification
            .Builder(context, CHANNEL_STATUS)
            .setSmallIcon(R.drawable.ic_terminal)
            .setContentTitle(statusTitle(computerName))
            .setContentText("Active while this phone was used last")
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(openPending)
            .addAction(pauseAction)
            .build()
    }

    fun postAlert(
        context: Context,
        alert: PhoneAlert.Notify,
        redactOnLockScreen: Boolean,
    ) {
        if (!hasPermission(context)) return
        ensureChannels(context)
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val tag = sessionTag(alert.computerId, alert.sessionId)
        val tapIntent =
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                putExtra(EXTRA_COMPUTER_ID, alert.computerId)
                putExtra(EXTRA_SESSION_ID, alert.sessionId)
            }
        val tapPending =
            PendingIntent.getActivity(
                context,
                tag.hashCode(),
                tapIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        val builder =
            Notification
                .Builder(context, CHANNEL_ALERTS)
                .setSmallIcon(R.drawable.ic_terminal)
                .setContentTitle(alert.title)
                .setContentText(alert.body)
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setAutoCancel(true)
                .setContentIntent(tapPending)
        if (redactOnLockScreen) {
            val publicVersion =
                Notification
                    .Builder(context, CHANNEL_ALERTS)
                    .setSmallIcon(R.drawable.ic_terminal)
                    .setContentTitle("Headquarter")
                    .setContentText(redactedBody())
                    .setCategory(Notification.CATEGORY_MESSAGE)
                    .build()
            builder.setVisibility(Notification.VISIBILITY_PRIVATE)
            builder.setPublicVersion(publicVersion)
        } else {
            builder.setVisibility(Notification.VISIBILITY_PUBLIC)
        }
        postedByComputer
            .computeIfAbsent(alert.computerId) { ConcurrentHashMap.newKeySet() }
            .add(tag)
        manager.notify(tag, ALERT_NOTIFICATION_ID, builder.build())
    }

    fun cancelAlert(
        context: Context,
        computerId: String,
        sessionId: String,
    ) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val tag = sessionTag(computerId, sessionId)
        postedByComputer[computerId]?.remove(tag)
        manager.cancel(tag, ALERT_NOTIFICATION_ID)
    }

    fun cancelForComputer(
        context: Context,
        computerId: String,
    ) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val prefix = "$computerId:"
        postedByComputer.remove(computerId)?.forEach { tag ->
            manager.cancel(tag, ALERT_NOTIFICATION_ID)
        }
        manager.activeNotifications.forEach { active ->
            val tag = active.tag
            if (tag != null && tag.startsWith(prefix)) {
                manager.cancel(tag, active.id)
            }
        }
    }
}
