package com.alfonsusenrico.headquarter

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Quiet foreground service that keeps the selected computer's link open while backgrounded
 * or locked ONLY when this phone is the host's last device used (add-phone-notifications D3).
 * Stops itself immediately when the owner returns to the app or interacts on a desktop.
 */
class AlertService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(
        intent: Intent?,
        flags: Int,
        startId: Int,
    ): Int {
        val core = (application as HeadquarterApp).core
        if (intent?.action == ACTION_PAUSE) {
            core.pauseBackgroundWatching()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        val notification = AlertNotifier.buildStatusNotification(this, core.phone.selectedComputerName())
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(
                    AlertNotifier.STATUS_NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING,
                )
            } else {
                startForeground(AlertNotifier.STATUS_NOTIFICATION_ID, notification)
            }
            Log.i("Headquarter", "alert service started")
        } catch (error: RuntimeException) {
            Log.i("Headquarter", "alert service refused: ${error.javaClass.simpleName}")
            core.pauseBackgroundWatching()
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        Log.i("Headquarter", "alert service stopped")
        super.onDestroy()
    }

    companion object {
        const val ACTION_PAUSE = "com.alfonsusenrico.headquarter.PAUSE_WATCHING"

        fun start(context: Context): Boolean =
            try {
                ContextCompat.startForegroundService(context, Intent(context, AlertService::class.java))
                true
            } catch (error: RuntimeException) {
                Log.i("Headquarter", "alert service start failed: ${error.javaClass.simpleName}")
                false
            }

        fun stop(context: Context) {
            context.stopService(Intent(context, AlertService::class.java))
        }
    }
}
