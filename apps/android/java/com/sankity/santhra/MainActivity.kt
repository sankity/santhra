package com.sankity.santhra

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import com.sankity.santhra.audio.SystemAudio
import com.sankity.santhra.overlay.CaptionOverlay
import com.sankity.santhra.overlay.ControlNotification
import dev.rune.RuneActivity

/**
 * Rune host plus Santhra's storage/bootstrap and the capture consent plumbing.
 *
 * The core must be pointed at `filesDir` before Rune builds its first view:
 * `RuneView` runs the Rust `init` from its constructor, and that reads the data
 * root. So load the library and bootstrap core before `super.onCreate`.
 */
class MainActivity : RuneActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        System.loadLibrary("santhra_android")
        initCore(filesDir.absolutePath, cacheDir.absolutePath)
        super.onCreate(savedInstanceState)
        ControlNotification.onAppStarted(this)
        handleControlIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleControlIntent(intent)
    }

    private fun handleControlIntent(intent: Intent?) {
        when (intent?.action) {
            ControlNotification.ACTION_START_LISTENING -> {
                intent.action = null
                ControlNotification.notifyStartPreparing()
                SystemAudio.prepareCapture(this)
            }
            ControlNotification.ACTION_OPEN_OVERLAY_PERMISSION -> {
                intent.action = null
                CaptionOverlay.requestPermission(this)
            }
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == SystemAudio.REQ_PERMISSIONS) {
            val audioIndex = permissions.indexOf(Manifest.permission.RECORD_AUDIO)
            val granted = if (audioIndex >= 0 && audioIndex < grantResults.size) {
                grantResults[audioIndex] == PackageManager.PERMISSION_GRANTED
            } else {
                checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
            }
            SystemAudio.onPermissionResult(granted, this)
            ControlNotification.refresh(this)
        }
    }

    override fun onResume() {
        super.onResume()
        CaptionOverlay.syncPermission(this)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        when (requestCode) {
            SystemAudio.REQ_CONSENT -> SystemAudio.onConsentResult(resultCode, data, this)
            CaptionOverlay.REQ_OVERLAY_PERMISSION -> CaptionOverlay.onPermissionResult(this)
        }
    }

    override fun onDestroy() {
        val finishing = isFinishing
        if (finishing) {
            CaptionOverlay.hide()
            ControlNotification.cancel(this)
        }
        nativeActivityDestroyed(finishing)
        super.onDestroy()
    }

    private external fun initCore(filesDir: String, cacheDir: String)

    /** Releases the current Activity reference and stops an active session when finishing. */
    private external fun nativeActivityDestroyed(isFinishing: Boolean)
}
