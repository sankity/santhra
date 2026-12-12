package com.sankity.santhra.audio

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import com.sankity.santhra.overlay.ControlNotification
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * AudioPlaybackCapture host consumed by `santhra-runtime/src/audio/android.rs`.
 *
 * Flow (Android 14 ordering matters): RECORD_AUDIO permission -> user consent
 * via `createScreenCaptureIntent` -> `CaptureService` foreground service
 * (type mediaProjection) -> `getMediaProjection()` inside the service ->
 * playback-capture `AudioRecord`. Rust calls `prepareCapture` from the Start
 * button, waits for [nativeCaptureState] RECORDING, then starts the session;
 * the capture thread's `acquire()` returns the ready record.
 *
 * State codes are shared with the Rust side.
 */
object SystemAudio {
    const val REQ_PERMISSIONS = 7101
    const val REQ_CONSENT = 7102

    const val STATE_IDLE = 0
    const val STATE_PREPARING = 1
    const val STATE_RECORDING = 2
    const val STATE_DENIED = 3
    const val STATE_FAILED = 4
    const val STATE_STOPPED = 5

    @Volatile
    private var record: AudioRecord? = null

    @Volatile
    private var projection: MediaProjection? = null

    @Volatile
    private var latch = CountDownLatch(1)

    @Volatile
    private var state = STATE_IDLE

    @Volatile
    private var intentionalStop = false

    @Volatile
    private var appContext: Context? = null

    @JvmStatic
    fun sampleRate(): Int = 48_000

    @JvmStatic
    fun channelCount(): Int = 2

    /** Called by Rust on the Start button; runs the async permission/consent flow. */
    @JvmStatic
    fun prepareCapture(activity: Activity) {
        appContext = activity.applicationContext
        if (state == STATE_PREPARING || state == STATE_RECORDING) return
        intentionalStop = false
        latch = CountDownLatch(1)
        setState(STATE_PREPARING, null)
        val granted = activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) {
            requestConsent(activity)
        } else {
            val perms = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                arrayOf(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS)
            } else {
                arrayOf(Manifest.permission.RECORD_AUDIO)
            }
            activity.requestPermissions(perms, REQ_PERMISSIONS)
        }
    }

    fun onPermissionResult(granted: Boolean, activity: Activity) {
        if (granted) {
            requestConsent(activity)
        } else {
            fail(STATE_DENIED, "RECORD_AUDIO permission denied")
        }
    }

    fun onConsentResult(resultCode: Int, data: Intent?, activity: Activity) {
        if (resultCode != Activity.RESULT_OK || data == null) {
            fail(STATE_DENIED, "media projection consent denied")
            return
        }
        val intent = Intent(activity, CaptureService::class.java)
            .putExtra(CaptureService.EXTRA_RESULT_CODE, resultCode)
            .putExtra(CaptureService.EXTRA_DATA, data)
        activity.startForegroundService(intent)
    }

    private fun requestConsent(activity: Activity) {
        val manager = activity.getSystemService(MediaProjectionManager::class.java)
        // On Android 14+ the default intent shows an app selector; captions need
        // the whole display (system playback), so pin it to the default display.
        val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
        } else {
            manager.createScreenCaptureIntent()
        }
        activity.startActivityForResult(intent, REQ_CONSENT)
    }

    /** Called by [CaptureService] after the record is built. */
    fun onRecordReady(record: AudioRecord, projection: MediaProjection) {
        this.record = record
        this.projection = projection
        setState(STATE_RECORDING, null)
        appContext?.let { ControlNotification.syncState(it, true) }
        latch.countDown()
    }

    fun onServiceFailed(reason: String) {
        fail(STATE_FAILED, reason)
    }

    /** Projection stopped by the user or the system (not by [release]). */
    fun onProjectionStopped() {
        if (intentionalStop) return
        cleanupRecord()
        fail(STATE_STOPPED, "media projection stopped")
    }

    /** Blocks the Rust capture thread until the record is ready (or setup failed). */
    @JvmStatic
    fun acquire(): AudioRecord? {
        // Fast-fail when no preparation is running (e.g. session reconnects after
        // release): only wait while a prepare cycle is actually in flight.
        if (record == null && state != STATE_PREPARING) return null
        try {
            latch.await(30, TimeUnit.SECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
        return record
    }

    @JvmStatic
    fun release() {
        intentionalStop = true
        cleanupRecord()
        projection?.stop()
        projection = null
        appContext?.stopService(Intent(appContext, CaptureService::class.java))
        latch = CountDownLatch(1)
        setState(STATE_IDLE, null)
    }

    private fun cleanupRecord() {
        record?.let {
            try {
                it.stop()
            } catch (_: IllegalStateException) {
                // already stopped
            }
            it.release()
        }
        record = null
    }

    private fun fail(code: Int, reason: String) {
        cleanupRecord()
        setState(code, reason)
        latch.countDown()
    }

    private fun setState(newState: Int, reason: String?) {
        state = newState
        try {
            nativeCaptureState(newState, reason ?: "")
        } catch (_: UnsatisfiedLinkError) {
            // Library not loaded yet (should not happen from MainActivity flow).
        }
    }

    /** JNI implemented in apps/android/src/lib.rs; wakes the Rune UI poll. */
    @JvmStatic
    external fun nativeCaptureState(state: Int, reason: String)
}
