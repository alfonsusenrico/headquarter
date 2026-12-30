package com.alfonsusenrico.headquarter

import android.app.KeyguardManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import com.alfonsusenrico.headquarter.ui.HeldPick
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.hq_mobile.Phone
import uniffi.hq_mobile.PhoneAlert
import uniffi.hq_mobile.newPhoneKey
import java.io.File

/** Target session carried by a tapped notification (add-phone-notifications D4). */
data class NotificationTarget(
    val computerId: String,
    val sessionId: String,
)

/**
 * The app's link to the Rust core: the [Phone], when it is connected (add-android-app D6),
 * background alert watching when this phone was used last (add-phone-notifications D3),
 * the app lock (D9) and the update check (D10). Screens read [version] and take new
 * snapshots from [phone] when it moves.
 */
class Core(
    private val context: Context,
) : DefaultLifecycleObserver {
    val settings = Settings(context)

    /** What the owner picked just before the app locked, sent once its session is back. */
    var heldPick: HeldPick? = null

    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val handler = Handler(Looper.getMainLooper())

    /** True when the phone's key could not be read and a new one was made: pair again. */
    var keyReplaced = false
        private set

    val phone: Phone = openPhone()

    private val versionFlow = MutableStateFlow(0UL)
    val version: StateFlow<ULong> = versionFlow

    private val lockedFlow = MutableStateFlow(lockAvailable() && settings.appLock)
    val locked: StateFlow<Boolean> = lockedFlow

    private val newerFlow = MutableStateFlow(savedNewer())
    val newer: StateFlow<NewerRelease?> = newerFlow

    private val pendingTargetFlow = MutableStateFlow<NotificationTarget?>(null)
    val pendingTarget: StateFlow<NotificationTarget?> = pendingTargetFlow

    private var watcher: Job? = null
    private var leftAt = 0L
    private var backgroundWatching = false
    private val disconnectLater = Runnable { phone.disconnect() }

    init {
        AlertNotifier.ensureChannels(context)
        syncNotificationSettings()
        followNetwork()
    }

    /**
     * Tells the core when the phone's network changes, which it cannot see by itself on Android.
     * Without it a session freezes until the old path times out (fix-phone-link-and-screen D1).
     */
    private fun followNetwork() {
        context.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = phone.networkChanged()

                override fun onLost(network: Network) = phone.networkChanged()
            },
        )
    }

    private fun openPhone(): Phone {
        val folder = context.filesDir
        val store = PhoneKey(File(folder, "phone.key"))
        val key =
            store.read() ?: newPhoneKey().also {
                // A key that cannot be read means the computers no longer know this phone.
                keyReplaced = File(folder, "phone.key").exists()
                File(folder, "computers.json").delete()
                store.write(it)
            }
        return Phone(key, folder.absolutePath)
    }

    /** Whether the phone has a screen lock, which the app lock needs (D9). */
    fun lockAvailable(): Boolean = context.getSystemService(KeyguardManager::class.java).isDeviceSecure

    fun syncNotificationSettings() {
        val enabled = settings.notificationsEnabled && AlertNotifier.hasPermission(context)
        phone.setNotifications(
            needsYou = enabled && settings.notifyNeedsYou,
            replied = enabled && settings.notifyReplied,
        )
        if (!enabled && backgroundWatching) {
            stopBackgroundWatching(disconnect = false)
        }
    }

    fun setPendingTarget(
        computerId: String?,
        sessionId: String?,
    ) {
        if (computerId.isNullOrBlank() || sessionId.isNullOrBlank()) return
        pendingTargetFlow.value = NotificationTarget(computerId, sessionId)
    }

    fun consumePendingTarget(): NotificationTarget? {
        val target = pendingTargetFlow.value
        pendingTargetFlow.value = null
        return target
    }

    fun unlocked() {
        lockedFlow.value = false
        phone.setBackgrounded(false)
        phone.connect()
        phone.interact()
        watch()
        checkForUpdate()
    }

    fun setAppLock(enabled: Boolean) {
        settings.appLock = enabled
    }

    /** Stops background watching immediately (e.g. from the status notification Pause action). */
    fun pauseBackgroundWatching() {
        handler.post { stopBackgroundWatching(disconnect = true) }
    }

    private fun stopBackgroundWatching(disconnect: Boolean) {
        if (backgroundWatching) {
            backgroundWatching = false
            AlertService.stop(context)
        }
        if (disconnect) {
            watcher?.cancel()
            phone.setBackgrounded(false)
            phone.disconnect()
        }
    }

    override fun onStart(owner: LifecycleOwner) {
        handler.removeCallbacks(disconnectLater)
        stopBackgroundWatching(disconnect = false)
        val away = SystemClock.elapsedRealtime() - leftAt
        if (leftAt != 0L && away > LOCK_AFTER_MS && settings.appLock && lockAvailable()) {
            lockedFlow.value = true
        }
        syncNotificationSettings()
        if (!lockedFlow.value) {
            phone.setBackgrounded(false)
            phone.connect()
            phone.interact()
            checkForUpdate()
        }
        watch()
    }

    override fun onStop(owner: LifecycleOwner) {
        leftAt = SystemClock.elapsedRealtime()
        syncNotificationSettings()
        val keepWatching =
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = settings.notificationsEnabled,
                hasPermission = AlertNotifier.hasPermission(context),
                isLastDevice = phone.isLastDevice(),
                isLocked = lockedFlow.value,
                hasComputer = phone.selectedComputerName() != null,
            )
        if (keepWatching) {
            backgroundWatching = true
            phone.setBackgrounded(true)
            if (AlertService.start(context)) {
                watch()
                return
            }
            backgroundWatching = false
            phone.setBackgrounded(false)
        }
        // A quick switch to another app keeps the session (D6).
        handler.postDelayed(disconnectLater, DISCONNECT_AFTER_MS)
        watcher?.cancel()
    }

    /**
     * Follows the core's change counter while the app is on screen or background-watching: it
     * waits in the core until something changes, then drains connection logs and alerts.
     */
    private fun watch() {
        if (watcher?.isActive == true) return
        watcher =
            scope.launch(Dispatchers.IO) {
                var seen = versionFlow.value
                while (isActive) {
                    val now = phone.waitChange(seen, WAIT_MS)
                    // How links were made and ended, connection events only (fix-phone-scroll-link D1).
                    phone.takeLinkLog().forEach { Log.i("Headquarter", it) }
                    handleAlerts(phone.takeAlerts())
                    if (now != seen) {
                        seen = now
                        versionFlow.value = now
                        delay(FRAME_MS)
                    }
                }
            }
    }

    private fun handleAlerts(alerts: List<PhoneAlert>) {
        if (alerts.isEmpty()) return
        val redact = settings.appLock && lockAvailable()
        for (alert in alerts) {
            when (alert) {
                is PhoneAlert.Notify -> {
                    AlertNotifier.postAlert(context, alert, redactOnLockScreen = redact)
                }

                is PhoneAlert.Clear -> {
                    AlertNotifier.cancelAlert(context, alert.computerId, alert.sessionId)
                }

                is PhoneAlert.StandDown -> {
                    AlertNotifier.cancelForComputer(context, alert.computerId)
                    if (backgroundWatching) {
                        Log.i("Headquarter", "alert service stopped: desktop active")
                        handler.post { stopBackgroundWatching(disconnect = true) }
                    }
                }
            }
        }
    }

    private fun checkForUpdate() {
        val installed = BuildConfig.VERSION_NAME
        val saved = newerFlow.value
        if (saved != null && !UpdateCheck.isNewer(saved.version, installed)) {
            settings.newerRelease = null
            newerFlow.value = null
        }
        val now = System.currentTimeMillis()
        if (!settings.updateCheck || now - settings.lastUpdateCheck < UpdateCheck.DAY_MS) return
        scope.launch(Dispatchers.IO) {
            val found =
                try {
                    UpdateCheck.latest(installed)
                } catch (error: java.io.IOException) {
                    Log.i("Headquarter", "update check failed: ${error.javaClass.simpleName}")
                    return@launch
                } catch (error: org.json.JSONException) {
                    android.util.Log.i("Headquarter", "update check failed: ${error.javaClass.simpleName}")
                    return@launch
                }
            settings.lastUpdateCheck = System.currentTimeMillis()
            settings.newerRelease = found?.let { "${it.version} ${it.page}" }
            newerFlow.value = found
        }
    }

    private fun savedNewer(): NewerRelease? {
        val saved = settings.newerRelease?.split(" ", limit = 2) ?: return null
        val page = saved.getOrElse(1) { "" }
        if (!page.startsWith("https://")) return null
        return NewerRelease(saved[0], page)
    }

    /** Runs a blocking core call off the main thread. */
    fun io(block: () -> Unit) {
        scope.launch(Dispatchers.IO) { block() }
    }

    /**
     * Runs terminal lifecycle calls (open, resize, close) sequentially off the main thread
     * so closing a previous screen never races with opening the next one.
     */
    fun terminal(block: () -> Unit) {
        scope.launch(terminalOps) { block() }
    }

    /**
     * Runs input to the open session off the main thread, one call at a time in the order given:
     * typed edits and keys must reach the agent as typed (refine-phone-typing-and-links D1).
     */
    fun input(block: () -> Unit) {
        scope.launch(inputs) { block() }
    }

    private val inputs = Dispatchers.IO.limitedParallelism(1)
    private val terminalOps = Dispatchers.IO.limitedParallelism(1)

    private companion object {
        const val DISCONNECT_AFTER_MS = 30_000L
        const val LOCK_AFTER_MS = 60_000L
        const val FRAME_MS = 16L
        const val WAIT_MS = 1_000u
    }
}
