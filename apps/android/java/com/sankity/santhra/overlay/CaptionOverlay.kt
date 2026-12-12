package com.sankity.santhra.overlay

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.RectF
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
import android.widget.FrameLayout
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
    const val EVENT_TOUCH_THROUGH_DISABLED = 3
    const val EVENT_SHOWN = 4

    const val STYLE_CARD = 0
    const val STYLE_TEXT_HIGHLIGHT = 1

    private class HighlightTextView(context: Context) : TextView(context) {
        var highlightEnabled: Boolean = false
        var highlightBgColor: Int = Color.TRANSPARENT
        var highlightPadX: Float = 0f
        var highlightPadY: Float = 0f
        var highlightRadius: Float = 0f
        var highlightLineGap: Float = 0f

        private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
        private val rect = RectF()

        override fun onDraw(canvas: Canvas) {
            if (highlightEnabled && Color.alpha(highlightBgColor) > 0) {
                val l = layout
                if (l != null && text.isNotEmpty()) {
                    bgPaint.color = highlightBgColor
                    val padLeft = totalPaddingLeft.toFloat()
                    val padTop = totalPaddingTop.toFloat()
                    val lineCount = l.lineCount
                    var prevDrawnBottom = -Float.MAX_VALUE
                    for (i in 0 until lineCount) {
                        val lineStart = l.getLineStart(i)
                        val lineEnd = l.getLineVisibleEnd(i)
                        if (lineStart >= lineEnd) continue
                        val left = (padLeft + l.getLineLeft(i) - highlightPadX).coerceAtLeast(0f)
                        val right = (padLeft + l.getLineRight(i) + highlightPadX).coerceAtMost(width.toFloat())
                        if (right <= left) continue
                        val lineTop = padTop + l.getLineTop(i)
                        val lineBottom = padTop + l.getLineBottom(i) - (if (i < lineCount - 1) l.spacingAdd else 0f)
                        var drawTop = (lineTop - highlightPadY).coerceAtLeast(0f)
                        if (prevDrawnBottom > -Float.MAX_VALUE / 2f) {
                            drawTop = drawTop.coerceAtLeast(prevDrawnBottom + highlightLineGap)
                        }
                        val drawBottom = (lineBottom + highlightPadY)
                            .coerceAtMost(height.toFloat())
                            .coerceAtLeast(drawTop + 1f)
                        prevDrawnBottom = drawBottom
                        rect.set(left, drawTop, right, drawBottom)
                        canvas.drawRoundRect(rect, highlightRadius, highlightRadius, bgPaint)
                    }
                }
            }
            super.onDraw(canvas)
        }
    }

    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    private var visibleFlag: Boolean = false

    @Volatile
    private var touchThroughFlag: Boolean = false

    private var appCtx: Context? = null
    private var windowContext: Context? = null
    private var windowManager: WindowManager? = null
    private var rootView: FrameLayout? = null
    private var contentCol: LinearLayout? = null
    private var headerRow: LinearLayout? = null
    private var primaryView: HighlightTextView? = null
    private var secondaryView: HighlightTextView? = null
    private var resizeGrip: View? = null
    private var layoutParams: WindowManager.LayoutParams? = null
    private var cardBg: GradientDrawable? = null
    private var headerBg: GradientDrawable? = null

    private var savedX: Int? = null
    private var savedY: Int? = null
    private var savedWidthPx: Int? = null
    private var savedHeightPx: Int? = null
    private var cardWidthPx: Int = 0
    private var cardHeightPx: Int = 0
    private var currentFontSizeSp: Float = 20f
    private var currentOpacity: Float = 0.80f
    private var currentDark: Boolean = true
    private var currentTouchThrough: Boolean = false
    private var currentStyleMode: Int = STYLE_CARD
    private var currentHighlightColorRgb: Int = 0x000000
    private var currentMaxLines: Int = 2
    private var currentPrimary: String = ""
    private var currentSecondary: String = ""
    private var currentIsPartial: Boolean = false
    private var currentWaitingText: String = "Listening for captions…"

    @JvmStatic
    fun hasPermission(context: Context): Boolean = Settings.canDrawOverlays(context)

    @JvmStatic
    fun isVisible(): Boolean = visibleFlag

    @JvmStatic
    fun isTouchThrough(): Boolean = touchThroughFlag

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
        styleMode: Int,
        highlightColorRgb: Int,
        waitingText: String,
    ) {
        val app = context.applicationContext
        appCtx = app
        if (!Settings.canDrawOverlays(app)) {
            syncPermission(app)
            return
        }
        visibleFlag = true
        touchThroughFlag = touchThrough
        currentStyleMode = if (styleMode == STYLE_TEXT_HIGHLIGHT) STYLE_TEXT_HIGHLIGHT else STYLE_CARD
        currentHighlightColorRgb = highlightColorRgb and 0x00FFFFFF
        currentWaitingText = waitingText
        mainHandler.post {
            if (rootView != null) {
                applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark, styleMode, highlightColorRgb)
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                ControlNotification.refresh(app)
                return@post
            }
            try {
                val wctx = ensureWindowContext(app)
                val wm = wctx.getSystemService(WindowManager::class.java) ?: return@post
                windowManager = wm

                val (screenW, screenH) = screenBounds(wctx, wm)
                val density = wctx.resources.displayMetrics.density
                val minWidthPx = (180f * density).roundToInt()
                val minHeightPx = (84f * density).roundToInt()
                val maxDefaultPx = (520f * density).roundToInt()
                val defaultWidthPx = minOf((screenW * 0.90f).roundToInt(), maxDefaultPx).coerceAtLeast(
                    (240f * density).roundToInt(),
                )
                val widthPx = (savedWidthPx ?: defaultWidthPx).coerceIn(minWidthPx, screenW.coerceAtLeast(minWidthPx))
                val heightPx = savedHeightPx?.coerceIn(minHeightPx, screenH.coerceAtLeast(minHeightPx))
                    ?: WindowManager.LayoutParams.WRAP_CONTENT
                cardWidthPx = widthPx
                cardHeightPx = savedHeightPx ?: 0

                val params = WindowManager.LayoutParams(
                    widthPx,
                    heightPx,
                    WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                    WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                        WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                    PixelFormat.TRANSLUCENT,
                ).apply {
                    gravity = Gravity.TOP or Gravity.START
                    x = (savedX ?: ((screenW - widthPx) / 2)).coerceIn(0, (screenW - widthPx).coerceAtLeast(0))
                    y = (savedY ?: (screenH - (220f * density).roundToInt())).coerceIn(
                        (48f * density).roundToInt().coerceAtMost((screenH - minHeightPx).coerceAtLeast(0)),
                        (screenH - minHeightPx).coerceAtLeast(0),
                    )
                }

                val view = buildView(wctx, density, params, wm)
                layoutParams = params
                rootView = view

                applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark, styleMode, highlightColorRgb)
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                wm.addView(view, params)
                visibleFlag = true
                ControlNotification.refresh(app)
            } catch (_: Exception) {
                cleanupViewsLocked()
                ControlNotification.refresh(app)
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
        styleMode: Int,
        highlightColorRgb: Int,
        waitingText: String,
    ) {
        val app = context.applicationContext
        appCtx = app
        touchThroughFlag = touchThrough
        currentTouchThrough = touchThrough
        currentStyleMode = if (styleMode == STYLE_TEXT_HIGHLIGHT) STYLE_TEXT_HIGHLIGHT else STYLE_CARD
        currentHighlightColorRgb = highlightColorRgb and 0x00FFFFFF
        currentWaitingText = waitingText
        mainHandler.post {
            if (rootView == null) {
                currentFontSizeSp = fontSizeSp.coerceIn(14f, 32f)
                currentMaxLines = maxLines.coerceIn(1, 5)
                currentOpacity = opacity.coerceIn(0.40f, 0.95f)
                currentDark = dark
                ControlNotification.refresh(app)
                return@post
            }
            val clampedLines = maxLines.coerceIn(1, 5)
            if (clampedLines != currentMaxLines && savedHeightPx != null) {
                savedHeightPx = null
                cardHeightPx = 0
                layoutParams?.height = WindowManager.LayoutParams.WRAP_CONTENT
            }
            applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark, styleMode, highlightColorRgb)
            applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
            ControlNotification.refresh(app)
        }
    }

    @JvmStatic
    fun syncStyle(
        context: Context,
        fontSizeSp: Float,
        maxLines: Int,
        opacity: Float,
        touchThrough: Boolean,
        dark: Boolean,
        styleMode: Int,
        highlightColorRgb: Int,
        waitingText: String,
    ) {
        val app = context.applicationContext
        appCtx = app
        currentFontSizeSp = fontSizeSp.coerceIn(14f, 32f)
        currentOpacity = opacity.coerceIn(0.40f, 0.95f)
        currentDark = dark
        currentTouchThrough = touchThrough
        touchThroughFlag = touchThrough
        currentStyleMode = if (styleMode == STYLE_TEXT_HIGHLIGHT) STYLE_TEXT_HIGHLIGHT else STYLE_CARD
        currentHighlightColorRgb = highlightColorRgb and 0x00FFFFFF
        currentWaitingText = waitingText
        val clampedLines = maxLines.coerceIn(1, 5)
        mainHandler.post {
            if (rootView != null) {
                if (clampedLines != currentMaxLines && savedHeightPx != null) {
                    savedHeightPx = null
                    cardHeightPx = 0
                    layoutParams?.height = WindowManager.LayoutParams.WRAP_CONTENT
                }
                applyStyleLocked(app, fontSizeSp, maxLines, opacity, touchThrough, dark, styleMode, highlightColorRgb)
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
            } else {
                currentMaxLines = clampedLines
            }
            ControlNotification.refresh(app)
        }
    }

    @JvmStatic
    fun toggleVisible(context: Context) {
        val app = context.applicationContext
        appCtx = app
        if (visibleFlag) {
            hide()
            notifyEvent(EVENT_CLOSED)
        } else if (hasPermission(app)) {
            show(
                app,
                currentFontSizeSp,
                currentMaxLines,
                currentOpacity,
                touchThroughFlag,
                currentDark,
                currentStyleMode,
                currentHighlightColorRgb,
                currentWaitingText,
            )
            notifyEvent(EVENT_SHOWN)
        }
    }

    @JvmStatic
    fun toggleTouchThrough(context: Context) {
        setTouchThrough(context, !touchThroughFlag)
    }

    @JvmStatic
    fun setTouchThrough(context: Context, enabled: Boolean) {
        val app = context.applicationContext
        appCtx = app
        touchThroughFlag = enabled
        currentTouchThrough = enabled
        mainHandler.post {
            currentTouchThrough = enabled
            touchThroughFlag = enabled
            if (rootView != null) {
                applyStyleLocked(
                    app,
                    currentFontSizeSp,
                    currentMaxLines,
                    currentOpacity,
                    enabled,
                    currentDark,
                    currentStyleMode,
                    currentHighlightColorRgb,
                )
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
            }
            ControlNotification.refresh(app)
        }
        notifyEvent(if (enabled) EVENT_TOUCH_THROUGH_ENABLED else EVENT_TOUCH_THROUGH_DISABLED)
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
        visibleFlag = false
        mainHandler.post {
            cleanupViewsLocked()
            appCtx?.let { ControlNotification.refresh(it) }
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
    ): FrameLayout {
        fun dp(v: Float): Int = (v * density).roundToInt()

        val bg = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = 16f * density
        }
        cardBg = bg

        val root = FrameLayout(ctx).apply {
            background = bg
            elevation = 8f * density
        }

        val col = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16f), dp(10f), dp(16f), dp(16f))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            )
        }
        contentCol = col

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
                // Apply lock mode immediately on Main Looper so touches pass through in 0 ms
                // even while MainActivity is paused in the background, then sync Rust state.
                val app = appCtx ?: ctx.applicationContext
                applyStyleLocked(
                    app,
                    currentFontSizeSp,
                    currentMaxLines,
                    currentOpacity,
                    true,
                    currentDark,
                    currentStyleMode,
                    currentHighlightColorRgb,
                )
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                ControlNotification.refresh(app)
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
                appCtx?.let { ControlNotification.refresh(it) }
                notifyEvent(EVENT_CLOSED)
            }
        }

        header.addView(liveDot)
        header.addView(brandLabel)
        header.addView(handleWrap)
        header.addView(lockBtn)
        header.addView(closeBtn)
        headerRow = header

        val primary = HighlightTextView(ctx).apply {
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setLineSpacing(0f, 1.28f)
            setShadowLayer(4f, 0f, 1.5f, 0xCC000000.toInt())
        }
        primaryView = primary

        val secondary = HighlightTextView(ctx).apply {
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            setLineSpacing(0f, 1.24f)
            setPadding(0, dp(4f), 0, 0)
            visibility = View.GONE
            setShadowLayer(3f, 0f, 1f, 0xB3000000.toInt())
        }
        secondaryView = secondary

        col.addView(header)
        col.addView(primary)
        col.addView(secondary)
        root.addView(col)

        val gripOutlinePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.argb(170, 0, 0, 0)
            strokeWidth = 3.6f * density
            strokeCap = Paint.Cap.ROUND
            style = Paint.Style.STROKE
        }
        val gripPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.argb(140, 255, 255, 255)
            strokeWidth = 1.8f * density
            strokeCap = Paint.Cap.ROUND
            style = Paint.Style.STROKE
        }
        val grip = object : View(ctx) {
            override fun onDraw(canvas: Canvas) {
                super.onDraw(canvas)
                val pad = 7f * density
                val w = width.toFloat()
                val h = height.toFloat()
                if (currentStyleMode == STYLE_TEXT_HIGHLIGHT) {
                    canvas.drawLine(w - pad - 10f * density, h - pad, w - pad, h - pad - 10f * density, gripOutlinePaint)
                    canvas.drawLine(w - pad - 5f * density, h - pad, w - pad, h - pad - 5f * density, gripOutlinePaint)
                }
                // Outer corner diagonal
                canvas.drawLine(w - pad - 10f * density, h - pad, w - pad, h - pad - 10f * density, gripPaint)
                // Inner corner diagonal
                canvas.drawLine(w - pad - 5f * density, h - pad, w - pad, h - pad - 5f * density, gripPaint)
            }
        }.apply {
            contentDescription = "Resize overlay"
            layoutParams = FrameLayout.LayoutParams(dp(36f), dp(36f), Gravity.BOTTOM or Gravity.END)
        }
        resizeGrip = grip
        root.addView(grip)

        root.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            val newW = right - left
            val newH = bottom - top
            val oldW = oldRight - oldLeft
            val oldH = oldBottom - oldTop
            if (newW > 0 && newH > 0 && (newW != oldW || newH != oldH)) {
                cardWidthPx = newW
                cardHeightPx = newH
                applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
            }
        }

        // Corner drag-to-resize (plus double-tap to reset height to automatic wrap).
        var resizeStartW = 0
        var resizeStartH = 0
        var resizeDownX = 0f
        var resizeDownY = 0f
        var resizing = false
        var lastTapMs = 0L
        val slop = dp(4f)

        grip.setOnTouchListener { _, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    resizeStartW = root.width.coerceAtLeast(dp(180f))
                    resizeStartH = root.height.coerceAtLeast(dp(84f))
                    resizeDownX = event.rawX
                    resizeDownY = event.rawY
                    resizing = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.rawX - resizeDownX).roundToInt()
                    val dy = (event.rawY - resizeDownY).roundToInt()
                    if (!resizing && (abs(dx) > slop || abs(dy) > slop)) {
                        resizing = true
                    }
                    if (resizing) {
                        val (sw, sh) = screenBounds(ctx, wm)
                        val minW = dp(180f)
                        val minH = dp(84f)
                        val maxW = (sw - params.x).coerceAtLeast(minW)
                        val maxH = (sh - params.y).coerceAtLeast(minH)
                        val newW = (resizeStartW + dx).coerceIn(minW, maxW)
                        val newH = (resizeStartH + dy).coerceIn(minH, maxH)
                        params.width = newW
                        params.height = newH
                        savedWidthPx = newW
                        savedHeightPx = newH
                        cardWidthPx = newW
                        cardHeightPx = newH
                        try {
                            wm.updateViewLayout(root, params)
                        } catch (_: IllegalArgumentException) {
                            // View already detached.
                        }
                        applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!resizing) {
                        val now = System.currentTimeMillis()
                        if (now - lastTapMs < 320L) {
                            savedHeightPx = null
                            cardHeightPx = 0
                            params.height = WindowManager.LayoutParams.WRAP_CONTENT
                            try {
                                wm.updateViewLayout(root, params)
                            } catch (_: IllegalArgumentException) {
                                // View already detached.
                            }
                            applyTextLocked(currentPrimary, currentSecondary, currentIsPartial)
                            lastTapMs = 0L
                        } else {
                            lastTapMs = now
                        }
                    }
                    resizing = false
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    resizing = false
                    true
                }
                else -> false
            }
        }

        // Smooth drag-to-move anywhere on screen, clamped within current display bounds.
        var startX = 0
        var startY = 0
        var downRawX = 0f
        var downRawY = 0f
        var dragging = false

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
        styleMode: Int,
        highlightColorRgb: Int,
    ) {
        val params = layoutParams ?: return
        val root = rootView ?: return
        val wm = windowManager ?: return
        val density = root.resources.displayMetrics.density
        fun dp(v: Float): Int = (v * density).roundToInt()

        val clampedOpacity = opacity.coerceIn(0.40f, 0.95f)
        val clampedLines = maxLines.coerceIn(1, 5)
        val clampedFont = fontSizeSp.coerceIn(14f, 32f)
        val isHighlight = styleMode == STYLE_TEXT_HIGHLIGHT
        val rgb = highlightColorRgb and 0x00FFFFFF
        appCtx = app
        currentFontSizeSp = clampedFont
        currentOpacity = clampedOpacity
        currentDark = dark
        currentTouchThrough = touchThrough
        touchThroughFlag = touchThrough
        currentStyleMode = if (isHighlight) STYLE_TEXT_HIGHLIGHT else STYLE_CARD
        currentHighlightColorRgb = rgb
        currentMaxLines = clampedLines

        if (isHighlight) {
            root.elevation = 0f
            cardBg?.setColor(Color.TRANSPARENT)
            cardBg?.setStroke(0, Color.TRANSPARENT)
            val pillBg = headerBg ?: GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = 999f * density
                setColor(Color.argb(185, 18, 19, 24))
            }.also { headerBg = it }
            headerRow?.apply {
                background = pillBg
                setPadding(dp(10f), dp(4f), dp(8f), dp(4f))
                (layoutParams as? LinearLayout.LayoutParams)?.bottomMargin = dp(6f)
            }

            val highlightAlpha = (clampedOpacity * 255f).roundToInt().coerceIn(90, 245)
            val hlR = (rgb shr 16) and 0xFF
            val hlG = (rgb shr 8) and 0xFF
            val hlB = rgb and 0xFF
            val primaryBg = Color.argb(highlightAlpha, hlR, hlG, hlB)
            val secondaryBg = Color.argb(
                (highlightAlpha * 0.88f).roundToInt().coerceIn(80, 235),
                hlR,
                hlG,
                hlB,
            )

            primaryView?.apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, clampedFont)
                this.maxLines = clampedLines
                setTextColor(Color.WHITE)
                highlightEnabled = true
                highlightBgColor = primaryBg
                highlightPadX = 8f * density
                highlightPadY = 1.5f * density
                highlightRadius = 6f * density
                highlightLineGap = 2f * density
                setPadding(dp(8f), dp(2f), dp(8f), dp(2f))
                setLineSpacing(4f * density, 1.28f)
                invalidate()
            }
            secondaryView?.apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, (clampedFont * 0.85f).coerceAtLeast(12f))
                this.maxLines = clampedLines
                setTextColor(Color.argb(208, 226, 232, 240))
                highlightEnabled = true
                highlightBgColor = secondaryBg
                highlightPadX = 8f * density
                highlightPadY = 1.5f * density
                highlightRadius = 6f * density
                highlightLineGap = 2f * density
                setPadding(dp(8f), dp(4f), dp(8f), dp(2f))
                setLineSpacing(4f * density, 1.24f)
                invalidate()
            }
        } else {
            root.elevation = 8f * density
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
                dp(1f).coerceAtLeast(1),
                Color.argb(42, 255, 255, 255),
            )
            headerRow?.apply {
                background = null
                setPadding(0, 0, 0, dp(6f))
                (layoutParams as? LinearLayout.LayoutParams)?.bottomMargin = 0
            }

            primaryView?.apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, clampedFont)
                this.maxLines = clampedLines
                setTextColor(Color.WHITE)
                highlightEnabled = false
                setPadding(0, 0, 0, 0)
                setLineSpacing(0f, 1.28f)
                invalidate()
            }
            secondaryView?.apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, (clampedFont * 0.85f).coerceAtLeast(12f))
                this.maxLines = clampedLines
                setTextColor(Color.argb(208, 226, 232, 240))
                highlightEnabled = false
                setPadding(0, dp(4f), 0, 0)
                setLineSpacing(0f, 1.24f)
                invalidate()
            }
        }

        headerRow?.visibility = if (touchThrough) View.GONE else View.VISIBLE
        resizeGrip?.visibility = if (touchThrough) View.GONE else View.VISIBLE
        resizeGrip?.invalidate()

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
            params.alpha = if (isHighlight) {
                maxAlpha
            } else {
                clampedOpacity.coerceIn(0.35f, maxAlpha)
            }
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
        val col = contentCol ?: return
        val pv = primaryView ?: return
        val sv = secondaryView ?: return
        val effectiveW = if (root.width > 0) root.width else cardWidthPx
        val availWidthPx = (effectiveW - col.paddingLeft - col.paddingRight).coerceAtLeast(1)
        val primaryAvailW = (availWidthPx - pv.paddingLeft - pv.paddingRight).coerceAtLeast(1)
        val secondaryAvailW = (availWidthPx - sv.paddingLeft - sv.paddingRight).coerceAtLeast(1)

        val (primaryLimit, secondaryLimit) = if (savedHeightPx == null) {
            Pair(currentMaxLines, currentMaxLines)
        } else {
            val density = root.resources.displayMetrics.density
            val effectiveH = if (root.height > 0) root.height else cardHeightPx
            val headerH = if (headerRow?.visibility == View.VISIBLE) {
                val baseHeader = headerRow?.height?.takeIf { it > 0 } ?: (34f * density).roundToInt()
                val marginBottom = (headerRow?.layoutParams as? LinearLayout.LayoutParams)?.bottomMargin ?: 0
                baseHeader + marginBottom
            } else {
                0
            }
            val pLineH = pv.lineHeight.coerceAtLeast(1)
            val sLineH = sv.lineHeight.coerceAtLeast(1)
            val pvPadV = pv.paddingTop + pv.paddingBottom
            val svPadV = if (secondary.isBlank()) 0 else sv.paddingTop + sv.paddingBottom
            val availTextH = (effectiveH - col.paddingTop - col.paddingBottom - headerH - pvPadV - svPadV)
                .coerceAtLeast(pLineH)
            if (secondary.isBlank()) {
                Pair((availTextH / pLineH).coerceIn(1, 20), 1)
            } else {
                val gapPx = (4f * density).roundToInt()
                val usableH = (availTextH - gapPx).coerceAtLeast(pLineH + sLineH)
                val pH = (usableH * 0.58f).roundToInt()
                val sH = (usableH - pH).coerceAtLeast(sLineH)
                Pair((pH / pLineH).coerceIn(1, 12), (sH / sLineH).coerceIn(1, 8))
            }
        }

        pv.maxLines = primaryLimit
        sv.maxLines = secondaryLimit

        if (primary.isBlank()) {
            pv.text = currentWaitingText
            pv.setTextColor(Color.argb(180, 226, 232, 240))
        } else {
            pv.text = tailVisualLines(pv, primary, primaryLimit, primaryAvailW)
            pv.setTextColor(if (isPartial) Color.argb(235, 241, 245, 249) else Color.WHITE)
        }
        if (secondary.isBlank()) {
            sv.visibility = View.GONE
            sv.text = ""
        } else {
            sv.visibility = View.VISIBLE
            sv.text = tailVisualLines(sv, secondary, secondaryLimit, secondaryAvailW)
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
        visibleFlag = false
        rootView = null
        contentCol = null
        headerRow = null
        primaryView = null
        secondaryView = null
        resizeGrip = null
        layoutParams = null
        cardBg = null
        headerBg = null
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
