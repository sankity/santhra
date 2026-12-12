package com.sankity.santhra.overlay

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Handler
import android.os.Looper
import com.sankity.santhra.MainActivity

/**
 * Unified Android control notification (`NOTIFICATION_ID = 4102`) providing quick background
 * controls for Start/Stop listening, Overlay On/Off, and Lock/Unlock touch-through mode.
 */
object ControlNotification {
    const val CHANNEL_ID = "capture"
    const val NOTIFICATION_ID = 4102

    const val ACTION_STOP_LISTENING = "com.sankity.santhra.action.STOP_LISTENING"
    const val ACTION_START_LISTENING = "com.sankity.santhra.action.START_LISTENING"
    const val ACTION_TOGGLE_OVERLAY = "com.sankity.santhra.action.TOGGLE_OVERLAY"
    const val ACTION_TOGGLE_LOCK = "com.sankity.santhra.action.TOGGLE_LOCK"
    const val ACTION_OPEN_OVERLAY_PERMISSION = "com.sankity.santhra.action.OPEN_OVERLAY_PERMISSION"

    const val CONTROL_STOP = 1
    const val CONTROL_START_PREPARING = 2

    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    private var appAlive: Boolean = true

    @Volatile
    private var isRecording: Boolean = false

    @Volatile
    private var everPosted: Boolean = false

    fun onAppStarted(context: Context) {
        val app = context.applicationContext
        appAlive = true
        ensureChannel(app)
        if (hasNotificationPermission(app)) {
            refresh(app)
        }
    }

    @JvmStatic
    fun syncState(context: Context, recording: Boolean) {
        val app = context.applicationContext
        isRecording = recording
        if (recording || everPosted || CaptionOverlay.isVisible()) {
            refresh(app)
        }
    }

    fun onCaptureStopped(context: Context) {
        val app = context.applicationContext
        isRecording = false
        if (!appAlive) return
        mainHandler.post {
            if (appAlive) {
                refresh(app)
            }
        }
    }

    fun cancel(context: Context) {
        appAlive = false
        isRecording = false
        everPosted = false
        context.applicationContext
            .getSystemService(NotificationManager::class.java)
            ?.cancel(NOTIFICATION_ID)
    }

    fun ensureChannel(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Santhra Controls",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    fun build(context: Context, recording: Boolean): Notification {
        ensureChannel(context)
        isRecording = recording
        everPosted = true

        val openAppIntent = PendingIntent.getActivity(
            context,
            4100,
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val action1 = if (recording) {
            val stopIntent = PendingIntent.getBroadcast(
                context,
                4101,
                Intent(context, ControlActionReceiver::class.java).setAction(ACTION_STOP_LISTENING),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            Notification.Action.Builder(null as Icon?, "Stop", stopIntent).build()
        } else {
            val startIntent = PendingIntent.getActivity(
                context,
                4102,
                Intent(context, MainActivity::class.java).apply {
                    action = ACTION_START_LISTENING
                    flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            Notification.Action.Builder(null as Icon?, "Start", startIntent).build()
        }

        val overlayVisible = CaptionOverlay.isVisible()
        val action2 = if (overlayVisible) {
            val offIntent = PendingIntent.getBroadcast(
                context,
                4103,
                Intent(context, ControlActionReceiver::class.java).setAction(ACTION_TOGGLE_OVERLAY),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            Notification.Action.Builder(null as Icon?, "Overlay Off", offIntent).build()
        } else if (CaptionOverlay.hasPermission(context)) {
            val onIntent = PendingIntent.getBroadcast(
                context,
                4103,
                Intent(context, ControlActionReceiver::class.java).setAction(ACTION_TOGGLE_OVERLAY),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            Notification.Action.Builder(null as Icon?, "Overlay On", onIntent).build()
        } else {
            val permIntent = PendingIntent.getActivity(
                context,
                4104,
                Intent(context, MainActivity::class.java).apply {
                    action = ACTION_OPEN_OVERLAY_PERMISSION
                    flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            Notification.Action.Builder(null as Icon?, "Overlay On", permIntent).build()
        }

        val locked = CaptionOverlay.isTouchThrough()
        val lockLabel = if (locked) "Unlock" else "Lock"
        val lockIntent = PendingIntent.getBroadcast(
            context,
            4105,
            Intent(context, ControlActionReceiver::class.java).setAction(ACTION_TOGGLE_LOCK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val action3 = Notification.Action.Builder(null as Icon?, lockLabel, lockIntent).build()

        val title = if (recording) "Santhra · Listening" else "Santhra · Ready"
        val subtitle = when {
            overlayVisible && locked -> "Overlay On · Locked"
            overlayVisible -> "Overlay On"
            else -> "Overlay Off"
        }

        val smallIcon = context.resources
            .getIdentifier("ic_stat_santhra", "drawable", context.packageName)
            .takeIf { it != 0 }
            ?: android.R.drawable.ic_media_play

        return Notification.Builder(context, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(subtitle)
            .setSmallIcon(smallIcon)
            .setContentIntent(openAppIntent)
            .setOnlyAlertOnce(true)
            .setOngoing(recording)
            .addAction(action1)
            .addAction(action2)
            .addAction(action3)
            .build()
    }

    fun refresh(context: Context) {
        val app = context.applicationContext
        if (!appAlive || !hasNotificationPermission(app)) return
        val manager = app.getSystemService(NotificationManager::class.java) ?: return
        manager.notify(NOTIFICATION_ID, build(app, isRecording))
    }

    private fun hasNotificationPermission(context: Context): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
    }

    fun notifyStopListening() {
        try {
            nativeControlAction(CONTROL_STOP)
        } catch (_: UnsatisfiedLinkError) {
            // Library not loaded.
        }
    }

    fun notifyStartPreparing() {
        try {
            nativeControlAction(CONTROL_START_PREPARING)
        } catch (_: UnsatisfiedLinkError) {
            // Library not loaded.
        }
    }

    @JvmStatic
    external fun nativeControlAction(action: Int)
}
