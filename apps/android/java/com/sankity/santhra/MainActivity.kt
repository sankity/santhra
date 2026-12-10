package com.sankity.santhra

import android.os.Bundle
import dev.rune.RuneActivity

/**
 * Rune host plus Santhra's storage bootstrap.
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
    }

    private external fun initCore(filesDir: String, cacheDir: String)
}
