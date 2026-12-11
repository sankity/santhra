package com.sankity.santhra.overlay

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Handles background notification action taps without notification-trampoline violations.
 */
class ControlActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext
        when (intent.action) {
            ControlNotification.ACTION_STOP_LISTENING -> ControlNotification.notifyStopListening()
            ControlNotification.ACTION_TOGGLE_OVERLAY -> CaptionOverlay.toggleVisible(app)
            ControlNotification.ACTION_TOGGLE_LOCK -> CaptionOverlay.toggleTouchThrough(app)
        }
    }
}
