package com.sankity.santhra.audio

import android.media.AudioRecord

/**
 * Host contract consumed by `santhra-runtime/src/audio/android.rs`.
 *
 * Phase 6.1 only proves the bridge: `acquire` returns null until 6.2 adds the
 * MediaProjection consent flow, the `mediaProjection` foreground service and the
 * AudioPlaybackCapture AudioRecord.
 */
object SystemAudio {
    @JvmStatic
    fun acquire(): AudioRecord? = null

    @JvmStatic
    fun sampleRate(): Int = 48_000

    @JvmStatic
    fun channelCount(): Int = 2

    @JvmStatic
    fun release() = Unit
}
