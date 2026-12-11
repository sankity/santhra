package com.sankity.santhra.audio

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import com.sankity.santhra.overlay.CaptionOverlay

/**
 * mediaProjection foreground service that owns the projection and the
 * playback-capture AudioRecord. Android 14 requires the service to be
 * started (as foreground, with this type) before `getMediaProjection()`.
 */
class CaptureService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_UNLOCK_OVERLAY) {
            CaptionOverlay.setTouchThrough(applicationContext, false)
            return START_NOT_STICKY
        }
        startInForeground()
        val resultCode = intent?.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
            ?: Activity.RESULT_CANCELED
        @Suppress("DEPRECATION")
        val data = intent?.getParcelableExtra<Intent>(EXTRA_DATA)
        if (data == null) {
            SystemAudio.onServiceFailed("missing media projection data")
            stopSelf()
            return START_NOT_STICKY
        }
        try {
            val manager = getSystemService(MediaProjectionManager::class.java)
            val projection = manager.getMediaProjection(resultCode, data)
            if (projection == null) {
                SystemAudio.onServiceFailed("media projection unavailable")
                stopSelf()
                return START_NOT_STICKY
            }
            projection.registerCallback(
                object : MediaProjection.Callback() {
                    override fun onStop() {
                        SystemAudio.onProjectionStopped()
                    }
                },
                Handler(Looper.getMainLooper()),
            )
            val config = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()
            val format = AudioFormat.Builder()
                .setSampleRate(SystemAudio.sampleRate())
                .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .build()
            val minBuffer = AudioRecord.getMinBufferSize(
                SystemAudio.sampleRate(),
                AudioFormat.CHANNEL_IN_STEREO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            val record = AudioRecord.Builder()
                .setAudioFormat(format)
                .setBufferSizeInBytes(maxOf(minBuffer, SystemAudio.sampleRate()))
                .setAudioPlaybackCaptureConfig(config)
                .build()
            if (record.state != AudioRecord.STATE_INITIALIZED) {
                val state = record.state
                record.release()
                projection.stop()
                SystemAudio.onServiceFailed("AudioRecord not initialized (state $state)")
                stopSelf()
                return START_NOT_STICKY
            }
            record.startRecording()
            SystemAudio.onRecordReady(record, projection)
        } catch (err: Exception) {
            SystemAudio.onServiceFailed("capture setup failed: ${err.message}")
            stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun startInForeground() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "Capture", NotificationManager.IMPORTANCE_LOW),
        )
        val unlockIntent = PendingIntent.getService(
            this,
            4103,
            Intent(this, CaptureService::class.java).setAction(ACTION_UNLOCK_OVERLAY),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val unlockAction = Notification.Action.Builder(
            null as Icon?,
            "Unlock overlay",
            unlockIntent,
        ).build()
        val notification = Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Santhra is capturing system audio")
            .setSmallIcon(android.R.drawable.ic_media_play)
            .addAction(unlockAction)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    companion object {
        const val EXTRA_RESULT_CODE = "resultCode"
        const val EXTRA_DATA = "data"
        const val ACTION_UNLOCK_OVERLAY = "com.sankity.santhra.action.UNLOCK_OVERLAY"
        private const val CHANNEL_ID = "capture"
        private const val NOTIFICATION_ID = 4102
    }
}
