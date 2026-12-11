package com.sankity.santhra.overlay

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.hardware.display.DisplayManager
import android.hardware.input.InputManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.StaticLayout
import android.util.DisplayMetrics
import android.util.TypedValue
import android.view.Display
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Native Android WindowManager floating caption overlay (`TYPE_APPLICATION_OVERLAY`).
 *
 * Uses pure Android platform APIs (API 26–36) with zero AndroidX dependencies so it compiles
 * directly via `scripts/android.sh`. On API 30+ it creates and reuses a `WindowContext` bound to
 * the default display; on API 31+ touch-through mode (`FLAG_NOT_TOUCHABLE`) automatically clamps
 * `LayoutParams.alpha` to `InputManager.maximumObscuringOpacityForTouch` so touches pass through
 * reliably to apps beneath the overlay.
 */
object CaptionOverlay {
    const val REQ_OVERLAY_PERMISSION = 7103

    const val EVENT_CLOSED = 1
    const val EVENT_TOUCH_THROUGH_ENABLED = 2

    private val mainHandler = Handler(Looper.getMainLooper())

    private var windowContext: Context? = null
    private var windowManager: WindowManager? = null
    private var rootView: LinearLayout? = null
    private var headerRow: LinearLayout? = null
    private var primaryView: TextView? = null
    private var secondaryView: TextView? = null
    private var layoutParams: WindowManager.LayoutParams? = null
    private var cardBg: GradientDrawable? = null

    private var savedX: Int? = null
    private var savedY: Int? = null
    private var cardWidthPx: Int = 0
    private var currentMaxLines: Int = 2
    private var currentPrimary: String = ""
    private var currentSecondary: String = ""
    private var currentIsPartial: Boolean = false
    private var currentWaitingText: String = "Listening for captions…"

    @JvmStatic
    fun hasPermission(context: Context): Boolean = Settings.canDrawOverlays(context)

    @JvmStatic
    fun requestPermission(activity: Activity) {
        mainHandler.post {
            try {
                val intent = Intent(
                    Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    Uri.parse("package:${activity.packageName}"),
                )
                @Suppress("DEPRECATION")
                activity.startActivityForResult(intent, REQ_OVERLAY_PERMISSION)
            } catch (_: Exception) {
                val fallback = Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION)
                @Suppress("DEPRECATION")
                activity.startActivityForResult(fallback, REQ_OVERLAY_PERMISSION)
            }
        }
    }

    fun onPermissionResult(context: Context) {
        syncPermission(context)
    }

    fun syncPermission(context: Context) {
        val granted = hasPermission(context)
        try {
            nativeOverlayPermission(granted)
        } catch (_: UnsatisfiedLinkError) {
            // Library not loaded yet.
        }
    }

    @JvmStatic
    fun show(
        context: Context,
        fontSizeSp: Float,
        maxLines: Int,
        opacity: Float,
        touchThrough: Boolean,
        dark: Boolean,
        waitingText: String,
    ) {
        val app = context.applicationContext
        if (!Settings.canDrawOverlays(app)) {
            syncPermission(app)
            return
        }
        currentWaitingText = waitingText
        mainHandler.post {
            if (rootView != null) {
                applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark)
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                return@post
            }
            try {
                val wctx = ensureWindowContext(app)
                val wm = wctx.getSystemService(WindowManager::class.java) ?: return@post
                windowManager = wm

                val (screenW, screenH) = screenBounds(wctx, wm)
                val density = wctx.resources.displayMetrics.density
                val maxWidthPx = (520f * density).roundToInt()
                val widthPx = minOf((screenW * 0.90f).roundToInt(), maxWidthPx).coerceAtLeast(
                    (240f * density).roundToInt(),
                )
                cardWidthPx = widthPx

                val params = WindowManager.LayoutParams(
                    widthPx,
                    WindowManager.LayoutParams.WRAP_CONTENT,
                    WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                    WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                        WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                    PixelFormat.TRANSLUCENT,
                ).apply {
                    gravity = Gravity.TOP or Gravity.START
                    x = savedX ?: ((screenW - widthPx) / 2).coerceAtLeast(0)
                    y = savedY ?: (screenH - (220f * density).roundToInt()).coerceAtLeast(
                        (48f * density).roundToInt(),
                    )
                }

                val view = buildView(wctx, density, params, wm)
                layoutParams = params
                rootView = view

                applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark)
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                wm.addView(view, params)
            } catch (_: Exception) {
                cleanupViewsLocked()
            }
        }
    }

    @JvmStatic
    fun updateStyle(
        context: Context,
        fontSizeSp: Float,
        maxLines: Int,
        opacity: Float,
        touchThrough: Boolean,
        dark: Boolean,
        waitingText: String,
    ) {
        val app = context.applicationContext
        currentWaitingText = waitingText
        mainHandler.post {
            if (rootView == null) return@post
            applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark)
            applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
        }
    }

    @JvmStatic
    fun updateText(primary: String, secondary: String, isPartial: Boolean) {
        mainHandler.post {
            currentPrimary = primary
            currentSecondary = secondary
            currentIsPartial = isPartial
            if (rootView == null) return@post
            applyTextLocked(primary, secondary, isPartial)
        }
    }

    @JvmStatic
    fun hide() {
        mainHandler.post {
            cleanupViewsLocked()
        }
    }

    private fun ensureWindowContext(app: Context): Context {
        windowContext?.let { return it }
        val created = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val dm = app.getSystemService(DisplayManager::class.java)
            val display = dm?.getDisplay(Display.DEFAULT_DISPLAY)
            if (display != null) {
                app.createDisplayContext(display)
                    .createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY, null)
            } else {
                app
            }
        } else {
            app
        }
        windowContext = created
        return created
    }

    private fun screenBounds(ctx: Context, wm: WindowManager): Pair<Int, Int> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = wm.currentWindowMetrics.bounds
            Pair(bounds.width(), bounds.height())
        } else {
            val dm = DisplayMetrics()
            @Suppress("DEPRECATION")
            wm.defaultDisplay.getRealMetrics(dm)
            Pair(dm.widthPixels, dm.heightPixels)
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun buildView(
        ctx: Context,
        density: Float,
        params: WindowManager.LayoutParams,
        wm: WindowManager,
    ): LinearLayout {
        fun dp(v: Float): Int = (v * density).roundToInt()

        val bg = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = 16f * density
        }
        cardBg = bg

        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = bg
            elevation = 8f * density
            setPadding(dp(16f), dp(10f), dp(16f), dp(14f))
        }

        // Compact Material 3 drag & quick-action header
        val header = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(6f))
        }

        val liveDot = View(ctx).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.parseColor("#EF4444"))
            }
            layoutParams = LinearLayout.LayoutParams(dp(7f), dp(7f)).apply {
                marginEnd = dp(6f)
            }
        }

        val brandLabel = TextView(ctx).apply {
            text = "Santhra"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setTextColor(Color.argb(175, 255, 255, 255))
        }

        val dragHandle = View(ctx).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = 2f * density
                setColor(Color.argb(85, 255, 255, 255))
            }
            layoutParams = LinearLayout.LayoutParams(dp(30f), dp(3.5f))
        }

        val handleWrap = LinearLayout(ctx).apply {
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            addView(dragHandle)
        }

        val lockBtn = TextView(ctx).apply {
            text = "Lock"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setTextColor(Color.argb(220, 255, 255, 255))
            gravity = Gravity.CENTER
            setPadding(dp(10f), dp(4f), dp(10f), dp(4f))
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = 999f * density
                setColor(Color.argb(36, 255, 255, 255))
            }
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply {
                marginEnd = dp(6f)
            }
            setOnClickListener {
                notifyEvent(EVENT_TOUCH_THROUGH_ENABLED)
            }
        }

        val closeBtn = TextView(ctx).apply {
            text = "×"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setTextColor(Color.argb(230, 255, 255, 255))
            gravity = Gravity.CENTER
            minWidth = dp(28f)
            minHeight = dp(28f)
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.argb(36, 255, 255, 255))
            }
            setOnClickListener {
                cleanupViewsLocked()
                notifyEvent(EVENT_CLOSED)
            }
        }

        header.addView(liveDot)
        header.addView(brandLabel)
        header.addView(handleWrap)
        header.addView(lockBtn)
        header.addView(closeBtn)
        headerRow = header

        val primary = TextView(ctx).apply {
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setLineSpacing(0f, 1.28f)
            setShadowLayer(4f, 0f, 1.5f, 0xCC000000.toInt())
        }
        primaryView = primary

        val secondary = TextView(ctx).apply {
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            setLineSpacing(0f, 1.24f)
            setPadding(0, dp(4f), 0, 0)
            visibility = View.GONE
            setShadowLayer(3f, 0f, 1f, 0xB3000000.toInt())
        }
        secondaryView = secondary

        root.addView(header)
        root.addView(primary)
        root.addView(secondary)

        root.addOnLayoutChangeListener { v, left, _, right, _, oldLeft, _, oldRight, _ ->
            val newW = right - left
            val oldW = oldRight - oldLeft
            if (newW > 0 && newW != oldW) {
                cardWidthPx = newW
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
            }
        }

        // Smooth drag-to-move anywhere on screen, clamped within current display bounds.
        var startX = 0
        var startY = 0
        var downRawX = 0f
        var downRawY = 0f
        var dragging = false
        val slop = dp(4f)

        root.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    startX = params.x
                    startY = params.y
                    downRawX = event.rawX
                    downRawY = event.rawY
                    dragging = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.rawX - downRawX).roundToInt()
                    val dy = (event.rawY - downRawY).roundToInt()
                    if (!dragging && (abs(dx) > slop || abs(dy) > slop)) {
                        dragging = true
                    }
                    if (dragging) {
                        val (sw, sh) = screenBounds(ctx, wm)
                        val maxX = (sw - root.width).coerceAtLeast(0)
                        val maxY = (sh - root.height).coerceAtLeast(0)
                        params.x = (startX + dx).coerceIn(0, maxX)
                        params.y = (startY + dy).coerceIn(0, maxY)
                        savedX = params.x
                        savedY = params.y
                        try {
                            wm.updateViewLayout(root, params)
                        } catch (_: IllegalArgumentException) {
                            // View already detached.
                        }
                    }
                    true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    dragging = false
                    true
                }
                else -> false
            }
        }

        return root
    }

    private fun applyStyleLocked(
        app: Context,
        fontSizeSp: Float,
        maxLines: Int,
        opacity: Float,
        touchThrough: Boolean,
        dark: Boolean,
    ) {
        val params = layoutParams ?: return
        val root = rootView ?: return
        val wm = windowManager ?: return
        val density = root.resources.displayMetrics.density

        val clampedOpacity = opacity.coerceIn(0.40f, 0.95f)
        val clampedLines = maxLines.coerceIn(1, 5)
        val clampedFont = fontSizeSp.coerceIn(14f, 32f)
        currentMaxLines = clampedLines

        // Card fill & stroke adapt to light/dark preference; in touch-through mode Android S+
        // requires LayoutParams.alpha <= maximumObscuringOpacityForTouch for touches to pass.
        val fillAlpha = if (touchThrough) {
            240
        } else {
            (clampedOpacity * 255f).roundToInt().coerceIn(90, 245)
        }
        val bgRgb = if (dark) Color.rgb(18, 19, 24) else Color.rgb(24, 26, 32)
        val fillColor = Color.argb(fillAlpha, Color.red(bgRgb), Color.green(bgRgb), Color.blue(bgRgb))
        cardBg?.setColor(fillColor)
        cardBg?.setStroke(
            (1f * density).roundToInt().coerceAtLeast(1),
            Color.argb(42, 255, 255, 255),
        )

        primaryView?.apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, clampedFont)
            this.maxLines = clampedLines
            setTextColor(Color.WHITE)
        }
        secondaryView?.apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, (clampedFont * 0.85f).coerceAtLeast(12f))
            this.maxLines = clampedLines
            setTextColor(Color.argb(208, 226, 232, 240))
        }

        headerRow?.visibility = if (touchThrough) View.GONE else View.VISIBLE

        if (touchThrough) {
            params.flags = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
            val maxAlpha = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                app.getSystemService(InputManager::class.java)
                    ?.maximumObscuringOpacityForTouch ?: 0.8f
            } else {
                1.0f
            }
            params.alpha = clampedOpacity.coerceIn(0.35f, maxAlpha)
        } else {
            params.flags = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
            params.alpha = 1.0f
        }

        if (root.isAttachedToWindow) {
            try {
                wm.updateViewLayout(root, params)
            } catch (_: IllegalArgumentException) {
                // Detached concurrently.
            }
        }
    }

    private fun tailVisualLines(
        tv: TextView,
        raw: String,
        maxLines: Int,
        availWidthPx: Int,
    ): String {
        if (raw.isBlank() || maxLines <= 0 || availWidthPx <= 0) return raw
        val layout = StaticLayout.Builder
            .obtain(raw, 0, raw.length, tv.paint, availWidthPx)
            .setLineSpacing(tv.lineSpacingExtra, tv.lineSpacingMultiplier)
            .setIncludePad(tv.includeFontPadding)
            .build()
        if (layout.lineCount <= maxLines) return raw
        val firstVisible = layout.lineCount - maxLines
        val start = layout.getLineStart(firstVisible).coerceIn(0, raw.length)
        return raw.substring(start).trimStart()
    }

    private fun applyTextLocked(primary: String, secondary: String, isPartial: Boolean) {
        val root = rootView ?: return
        val pv = primaryView ?: return
        val sv = secondaryView ?: return
        val effectiveW = if (root.width > 0) root.width else cardWidthPx
        val availWidthPx = (effectiveW - root.paddingLeft - root.paddingRight).coerceAtLeast(1)

        if (primary.isBlank()) {
            pv.text = currentWaitingText
            pv.setTextColor(Color.argb(180, 226, 232, 240))
        } else {
            pv.text = tailVisualLines(pv, primary, currentMaxLines, availWidthPx)
            pv.setTextColor(if (isPartial) Color.argb(235, 241, 245, 249) else Color.WHITE)
        }
        if (secondary.isBlank()) {
            sv.visibility = View.GONE
            sv.text = ""
        } else {
            sv.visibility = View.VISIBLE
            sv.text = tailVisualLines(sv, secondary, currentMaxLines, availWidthPx)
        }
    }

    private fun cleanupViewsLocked() {
        val view = rootView
        val wm = windowManager
        if (view != null && wm != null) {
            try {
                wm.removeViewImmediate(view)
            } catch (_: Exception) {
                try {
                    wm.removeView(view)
                } catch (_: Exception) {
                    // Already removed.
                }
            }
        }
        rootView = null
        headerRow = null
        primaryView = null
        secondaryView = null
        layoutParams = null
        cardBg = null
    }

    private fun notifyEvent(event: Int) {
        try {
            nativeOverlayEvent(event)
        } catch (_: UnsatisfiedLinkError) {
            // Library not loaded yet.
        }
    }

    @JvmStatic
    external fun nativeOverlayPermission(granted: Boolean)

    @JvmStatic
    external fun nativeOverlayEvent(event: Int)
}
