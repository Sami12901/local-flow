package com.localflow.app

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.text.TextUtils
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs
import kotlin.math.sqrt

/**
 * Wispr Flow inspired Android Floating Flow Bubble:
 * - Rests cleanly at 52dp along the persisted left/right screen edge & vertical ratio.
 * - Tapping waits for confirmed AudioRecord start before expanding into an in-place
 *   frosted dark pill ([✕] [Waveform] [✓]) over any app.
 * - Dragging near bottom-center snoozes for 10 min with an automatic Handler wake timer;
 *   optional double-shake (debounced 400ms) wakes early when `android_shake_to_wake` is enabled.
 */
class OverlayBubbleService : Service(), SensorEventListener {

    companion object {
        const val ACTION_STOP_SERVICE = "com.localflow.app.ACTION_STOP_BUBBLE"
        private const val SNOOZE_DURATION_MS = 10 * 60 * 1000L
        private const val SHAKE_DEBOUNCE_MS = 400L
        private const val SHAKE_WINDOW_MS = 1200L
        private const val START_TIMEOUT_MS = 4500L
        private const val DEFAULT_Y_FRACTION = 0.35f
        private const val MIN_Y_FRACTION = 0.06f
        private const val MAX_Y_FRACTION = 0.88f
        private const val ORB_SIZE_DP = 52
    }

    private lateinit var windowManager: WindowManager
    private var rootFrame: FrameLayout? = null
    private var idleOrb: FrameLayout? = null
    private var activePill: LinearLayout? = null
    private var waveContainer: LinearLayout? = null
    private var waveBars: List<View> = emptyList()
    private var statusLabel: TextView? = null
    private var doneBtn: TextView? = null
    private var cancelBtn: TextView? = null
    private var params: WindowManager.LayoutParams? = null
    private var sensorManager: SensorManager? = null
    private var sensorRegistered = false
    private val uiHandler = Handler(Looper.getMainLooper())
    private var autoResetRunnable: Runnable? = null
    private var snoozeWakeRunnable: Runnable? = null
    private var startTimeoutRunnable: Runnable? = null

    private var currentPhase = "idle"
    private var isSnoozed = false
    private var snoozeUntilMs = 0L
    private var lastShakeMs = 0L
    private var shakeCount = 0
    private var isRightEdge = true
    private var yFraction = DEFAULT_Y_FRACTION

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        LocalFlowBridge.registerOverlayService(this)
        loadBubblePosition()
        try {
            startForegroundCompat()
            windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
            sensorManager = getSystemService(Context.SENSOR_SERVICE) as? SensorManager
            createBubble()
        } catch (_: Throwable) {
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP_SERVICE) {
            stopSelf()
            return START_NOT_STICKY
        }
        try {
            startForegroundCompat()
        } catch (_: Throwable) {
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Keep the user-enabled floating bubble alive when the Hub task is swiped away.
        super.onTaskRemoved(rootIntent)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        reclampBubblePosition()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun loadBubblePosition() {
        val prefs = LocalFlowBridge.getPrefs(this)
        isRightEdge = prefs?.getBoolean(LocalFlowBridge.KEY_BUBBLE_RIGHT, true) ?: true
        yFraction = (prefs?.getFloat(LocalFlowBridge.KEY_BUBBLE_Y_FRAC, DEFAULT_Y_FRACTION)
            ?: DEFAULT_Y_FRACTION).coerceIn(MIN_Y_FRACTION, MAX_Y_FRACTION)
    }

    private fun saveBubblePosition(rightEdge: Boolean, yFrac: Float) {
        isRightEdge = rightEdge
        yFraction = yFrac.coerceIn(MIN_Y_FRACTION, MAX_Y_FRACTION)
        LocalFlowBridge.getPrefs(this)?.edit()
            ?.putBoolean(LocalFlowBridge.KEY_BUBBLE_RIGHT, isRightEdge)
            ?.putFloat(LocalFlowBridge.KEY_BUBBLE_Y_FRAC, yFraction)
            ?.apply()
    }

    private fun computeIdleX(screenW: Int, orbSize: Int): Int {
        return if (isRightEdge) {
            (screenW - orbSize - dp(12)).coerceAtLeast(dp(6))
        } else {
            dp(12)
        }
    }

    private fun computeIdleY(screenH: Int, orbSize: Int): Int {
        val maxY = (screenH - orbSize - dp(32)).coerceAtLeast(dp(32))
        return (screenH * yFraction).toInt().coerceIn(dp(32), maxY)
    }

    private fun reclampBubblePosition() {
        val root = rootFrame ?: return
        val lp = params ?: return
        val screenW = resources.displayMetrics.widthPixels
        val screenH = resources.displayMetrics.heightPixels
        if (currentPhase == "idle") {
            val orbSize = dp(ORB_SIZE_DP)
            lp.width = orbSize
            lp.height = orbSize
            lp.x = computeIdleX(screenW, orbSize)
            lp.y = computeIdleY(screenH, orbSize)
        } else {
            val maxW = (screenW - dp(24)).coerceAtLeast(dp(120))
            lp.width = lp.width.coerceIn(dp(120), maxW)
            lp.x = ((screenW - lp.width) / 2).coerceAtLeast(dp(8))
            val maxY = (screenH - lp.height - dp(32)).coerceAtLeast(dp(32))
            lp.y = lp.y.coerceIn(dp(32), maxY)
        }
        try {
            windowManager.updateViewLayout(root, lp)
        } catch (_: Throwable) {
        }
    }

    private fun pillDrawable(fillHex: String, strokeHex: String, radiusDp: Float = 28f): GradientDrawable {
        val d = resources.displayMetrics.density
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusDp * d
            setColor(Color.parseColor(fillHex))
            setStroke((1.1f * d).toInt().coerceAtLeast(1), Color.parseColor(strokeHex))
        }
    }

    private fun startForegroundCompat() {
        val channelId = "local_flow_bubble"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val mgr = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
            val ch = NotificationChannel(
                channelId,
                "Local Flow Floating Dictation",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                setShowBadge(false)
            }
            mgr?.createNotificationChannel(ch)
        }
        val launchIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val stopIntent = PendingIntent.getService(
            this,
            2,
            Intent(this, OverlayBubbleService::class.java).apply { action = ACTION_STOP_SERVICE },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, channelId)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        val notification = builder
            .setContentTitle("Local Flow Ready")
            .setContentText("Tap the floating orb in any app to dictate offline")
            .setSmallIcon(R.drawable.ic_notification)
            .setContentIntent(launchIntent)
            .addAction(0, "Stop", stopIntent)
            .setOngoing(true)
            .build()
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(101, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(101, notification)
            }
        } catch (_: Throwable) {
            try {
                startForeground(101, notification)
            } catch (_: Throwable) {
            }
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun createBubble() {
        val screenW = resources.displayMetrics.widthPixels
        val screenH = resources.displayMetrics.heightPixels
        val orbSize = dp(ORB_SIZE_DP)

        val root = FrameLayout(this)

        // Resting 52dp Local Flow Orb
        val orb = FrameLayout(this).apply {
            setPadding(dp(12), dp(12), dp(12), dp(12))
            elevation = dp(8).toFloat()
            contentDescription = "Local Flow dictation bubble. Tap to start dictating, drag to move, or drag to bottom center to snooze."
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.parseColor("#EC141513"))
                setStroke(dp(1).coerceAtLeast(1), Color.parseColor("#55E8D5FF"))
            }
            val icon = ImageView(this@OverlayBubbleService).apply {
                setImageResource(R.drawable.flow_mark_light)
                scaleType = ImageView.ScaleType.FIT_CENTER
                contentDescription = null
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            addView(icon)
        }
        idleOrb = orb

        // In-place Expanded Recording / Status Pill
        val pill = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8), dp(6), dp(8), dp(6))
            elevation = dp(10).toFloat()
            background = pillDrawable("#F2141513", "#5CE8D5FF")
            visibility = View.GONE
        }

        val cancel = TextView(this).apply {
            text = "✕"
            contentDescription = "Cancel dictation"
            setTextColor(Color.parseColor("#FDFBF2"))
            textSize = 14f
            gravity = Gravity.CENTER
            background = pillDrawable("#29FFFFFF", "#22FFFFFF", 18f)
            setOnClickListener {
                cancelStartTimeout()
                LocalFlowBridge.dispatchOverlayAction("bubble_cancel")
                if (currentPhase == "starting" || currentPhase == "error") {
                    onRustOverlayStatus("idle", 0f, "")
                }
            }
        }
        cancelBtn = cancel
        pill.addView(cancel, LinearLayout.LayoutParams(dp(32), dp(32)).apply { marginEnd = dp(8) })

        val wave = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        }
        val bars = (0 until 7).map { i ->
            View(this).apply {
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                background = GradientDrawable().apply {
                    shape = GradientDrawable.RECTANGLE
                    cornerRadius = dp(4).toFloat()
                    setColor(Color.parseColor(if (i % 2 == 0) "#E8D5FF" else "#34A884"))
                }
            }.also { bar ->
                wave.addView(bar, LinearLayout.LayoutParams(dp(3), dp(8)).apply {
                    marginStart = dp(2)
                    marginEnd = dp(2)
                })
            }
        }
        waveBars = bars
        waveContainer = wave
        pill.addView(wave, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(24)).apply {
            marginEnd = dp(8)
        })

        val label = TextView(this).apply {
            text = "Listening…"
            contentDescription = "Dictation status"
            setTextColor(Color.parseColor("#FDFBF2"))
            textSize = 12.5f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            visibility = View.GONE
            setOnClickListener {
                if (currentPhase == "error") {
                    LocalFlowBridge.dispatchOverlayAction("bubble_open_hub")
                }
            }
        }
        statusLabel = label
        pill.addView(label, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
            marginEnd = dp(6)
        })

        val done = TextView(this).apply {
            text = "✓"
            contentDescription = "Stop and transcribe dictation"
            setTextColor(Color.parseColor("#1A1A1A"))
            textSize = 15f
            gravity = Gravity.CENTER
            background = pillDrawable("#E8D5FF", "#1A1A1A", 18f)
            setOnClickListener {
                cancelStartTimeout()
                LocalFlowBridge.dispatchOverlayAction("bubble_stop")
            }
        }
        doneBtn = done
        pill.addView(done, LinearLayout.LayoutParams(dp(34), dp(32)))
        activePill = pill

        root.addView(orb, FrameLayout.LayoutParams(orbSize, orbSize))
        root.addView(pill, FrameLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(46)))

        val overlayType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        } else {
            @Suppress("DEPRECATION")
            WindowManager.LayoutParams.TYPE_PHONE
        }

        val lp = WindowManager.LayoutParams(
            orbSize,
            orbSize,
            overlayType,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = computeIdleX(screenW, orbSize)
            y = computeIdleY(screenH, orbSize)
        }

        var startX = 0
        var startY = 0
        var touchX = 0f
        var touchY = 0f

        orb.setOnTouchListener { view, event ->
            val curW = resources.displayMetrics.widthPixels
            val curH = resources.displayMetrics.heightPixels
            when (event.action) {
                MotionEvent.ACTION_DOWN -> {
                    startX = lp.x
                    startY = lp.y
                    touchX = event.rawX
                    touchY = event.rawY
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    if (isSnoozed) return@setOnTouchListener true
                    lp.x = (startX + (event.rawX - touchX).toInt())
                        .coerceIn(dp(6), (curW - orbSize - dp(6)).coerceAtLeast(dp(6)))
                    lp.y = (startY + (event.rawY - touchY).toInt())
                        .coerceIn(dp(32), (curH - orbSize - dp(32)).coerceAtLeast(dp(32)))
                    try {
                        windowManager.updateViewLayout(root, lp)
                    } catch (_: Throwable) {
                    }

                    if (event.rawY > curH * 0.85f &&
                        event.rawX > curW * 0.32f &&
                        event.rawX < curW * 0.68f
                    ) {
                        snoozeForTenMinutes()
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (isSnoozed) return@setOnTouchListener true
                    val moved = abs(event.rawX - touchX) > 14 || abs(event.rawY - touchY) > 14
                    if (!moved && currentPhase == "idle") {
                        view.performClick()
                        beginStartingDictation()
                    } else if (moved) {
                        val dockRight = lp.x + orbSize / 2 >= curW / 2
                        val newYFrac = if (curH > 0) lp.y.toFloat() / curH.toFloat() else DEFAULT_Y_FRACTION
                        saveBubblePosition(dockRight, newYFrac)
                        lp.x = computeIdleX(curW, orbSize)
                        lp.y = computeIdleY(curH, orbSize)
                        try {
                            windowManager.updateViewLayout(root, lp)
                        } catch (_: Throwable) {
                        }
                    }
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    if (!isSnoozed && currentPhase == "idle") {
                        val dockRight = lp.x + orbSize / 2 >= curW / 2
                        val newYFrac = if (curH > 0) lp.y.toFloat() / curH.toFloat() else DEFAULT_Y_FRACTION
                        saveBubblePosition(dockRight, newYFrac)
                        lp.x = computeIdleX(curW, orbSize)
                        lp.y = computeIdleY(curH, orbSize)
                        try {
                            windowManager.updateViewLayout(root, lp)
                        } catch (_: Throwable) {
                        }
                    }
                    true
                }
                else -> false
            }
        }

        rootFrame = root
        params = lp
        try {
            windowManager.addView(root, lp)
        } catch (_: Throwable) {
        }
    }

    private fun beginStartingDictation() {
        cancelStartTimeout()
        // Wait for confirmed AudioRecord start / Rust "recording" status before showing active waveform.
        onRustOverlayStatus("starting", 0f, "Starting mic…")
        LocalFlowBridge.dispatchOverlayAction("bubble_start")
        val r = Runnable {
            if (currentPhase == "starting") {
                onRustOverlayStatus("error", 0f, "Mic didn't start — tap Hub")
            }
        }
        startTimeoutRunnable = r
        uiHandler.postDelayed(r, START_TIMEOUT_MS)
    }

    private fun cancelStartTimeout() {
        startTimeoutRunnable?.let { uiHandler.removeCallbacks(it) }
        startTimeoutRunnable = null
    }

    fun onRustOverlayStatus(phase: String, rms: Float, message: String) {
        val root = rootFrame ?: return
        val lp = params ?: return
        val orb = idleOrb ?: return
        val pill = activePill ?: return
        val wave = waveContainer ?: return
        val label = statusLabel ?: return
        val done = doneBtn ?: return
        val cancel = cancelBtn ?: return

        autoResetRunnable?.let { uiHandler.removeCallbacks(it) }
        autoResetRunnable = null
        if (phase != "starting") {
            cancelStartTimeout()
        }
        currentPhase = phase
        val screenW = resources.displayMetrics.widthPixels
        val screenH = resources.displayMetrics.heightPixels

        when (phase) {
            "starting" -> {
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable("#F2141513", "#66E8D5FF")
                cancel.visibility = View.VISIBLE
                wave.visibility = View.GONE
                done.visibility = View.GONE
                label.visibility = View.VISIBLE
                label.text = if (message.isNotEmpty()) message else "Starting mic…"
                label.contentDescription = label.text
                val w = dp(176).coerceAtMost((screenW - dp(24)).coerceAtLeast(dp(120)))
                lp.width = w
                lp.height = dp(44)
                lp.x = ((screenW - w) / 2).coerceAtLeast(dp(8))
            }
            "recording" -> {
                val showSilentWarning = message.contains("silent", ignoreCase = true)
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable(
                    "#F2141513",
                    if (showSilentWarning) "#88F59E0B" else "#88E8D5FF"
                )
                cancel.visibility = View.VISIBLE
                wave.visibility = if (showSilentWarning) View.GONE else View.VISIBLE
                label.visibility = if (showSilentWarning) View.VISIBLE else View.GONE
                if (showSilentWarning) {
                    label.text = message
                    label.contentDescription = message
                }
                done.visibility = View.VISIBLE
                val level = rms.coerceIn(0.08f, 1.0f)
                waveBars.forEachIndexed { idx, bar ->
                    val mult = if (idx == 3) 1.0f else if (idx == 2 || idx == 4) 0.85f else 0.65f
                    val h = dp((5 + (level * 18f * mult)).toInt().coerceIn(4, 22))
                    bar.layoutParams = (bar.layoutParams as LinearLayout.LayoutParams).apply { height = h }
                    bar.requestLayout()
                }
                val targetW = if (showSilentWarning) dp(256) else dp(186)
                val w = targetW.coerceAtMost((screenW - dp(24)).coerceAtLeast(dp(120)))
                lp.width = w
                lp.height = dp(48)
                lp.x = ((screenW - w) / 2).coerceAtLeast(dp(8))
            }
            "processing" -> {
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable("#F2141513", "#6634A884")
                cancel.visibility = View.GONE
                wave.visibility = View.GONE
                done.visibility = View.GONE
                label.visibility = View.VISIBLE
                label.text = if (message.isNotEmpty()) message else "Transcribing…"
                label.contentDescription = label.text
                val w = dp(164).coerceAtMost((screenW - dp(24)).coerceAtLeast(dp(120)))
                lp.width = w
                lp.height = dp(44)
                lp.x = ((screenW - w) / 2).coerceAtLeast(dp(8))
            }
            "copied" -> {
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable("#F0054D3D", "#8834A884")
                cancel.visibility = View.GONE
                wave.visibility = View.GONE
                done.visibility = View.GONE
                label.visibility = View.VISIBLE
                label.text = "Copied ✓ — Tap Paste"
                label.contentDescription = "Transcript copied to clipboard"
                val w = dp(196).coerceAtMost((screenW - dp(24)).coerceAtLeast(dp(120)))
                lp.width = w
                lp.height = dp(44)
                lp.x = ((screenW - w) / 2).coerceAtLeast(dp(8))
                val r = Runnable { onRustOverlayStatus("idle", 0f, "") }
                autoResetRunnable = r
                uiHandler.postDelayed(r, 2400L)
            }
            "error" -> {
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable("#F22A1215", "#88EF4444")
                cancel.visibility = View.VISIBLE
                wave.visibility = View.GONE
                done.visibility = View.GONE
                label.visibility = View.VISIBLE
                label.text = if (message.isNotEmpty()) message else "Tap to setup in Hub"
                label.contentDescription = "${label.text}. Tap to open Local Flow Hub."
                val w = dp(256).coerceAtMost((screenW - dp(24)).coerceAtLeast(dp(120)))
                lp.width = w
                lp.height = dp(46)
                lp.x = ((screenW - w) / 2).coerceAtLeast(dp(8))
                val r = Runnable { onRustOverlayStatus("idle", 0f, "") }
                autoResetRunnable = r
                uiHandler.postDelayed(r, 4200L)
            }
            else -> {
                currentPhase = "idle"
                pill.visibility = View.GONE
                orb.visibility = View.VISIBLE
                val orbSize = dp(ORB_SIZE_DP)
                lp.width = orbSize
                lp.height = orbSize
                lp.x = computeIdleX(screenW, orbSize)
                lp.y = computeIdleY(screenH, orbSize)
            }
        }
        try {
            windowManager.updateViewLayout(root, lp)
        } catch (_: Throwable) {
        }
    }

    private fun registerShakeSensorIfEnabled() {
        if (sensorRegistered) return
        if (!LocalFlowBridge.isShakeToWakeEnabled(this)) return
        val accel = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER) ?: return
        try {
            sensorRegistered = sensorManager?.registerListener(
                this,
                accel,
                SensorManager.SENSOR_DELAY_UI
            ) == true
        } catch (_: Throwable) {
            sensorRegistered = false
        }
    }

    private fun unregisterShakeSensor() {
        if (!sensorRegistered) return
        try {
            sensorManager?.unregisterListener(this)
        } catch (_: Throwable) {
        }
        sensorRegistered = false
    }

    private fun snoozeForTenMinutes() {
        snoozeWakeRunnable?.let { uiHandler.removeCallbacks(it) }
        snoozeWakeRunnable = null
        cancelStartTimeout()

        isSnoozed = true
        shakeCount = 0
        lastShakeMs = 0L
        snoozeUntilMs = System.currentTimeMillis() + SNOOZE_DURATION_MS
        rootFrame?.visibility = View.GONE
        registerShakeSensorIfEnabled()

        val wakeTask = Runnable { wakeBubble() }
        snoozeWakeRunnable = wakeTask
        uiHandler.postDelayed(wakeTask, SNOOZE_DURATION_MS)

        try {
            @Suppress("DEPRECATION")
            val vib = getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vib?.vibrate(VibrationEffect.createOneShot(60, VibrationEffect.DEFAULT_AMPLITUDE))
            } else {
                @Suppress("DEPRECATION")
                vib?.vibrate(60L)
            }
        } catch (_: Throwable) {
        }
    }

    override fun onSensorChanged(event: SensorEvent?) {
        val e = event ?: return
        if (!isSnoozed) return
        val now = System.currentTimeMillis()
        if (now >= snoozeUntilMs) {
            wakeBubble()
            return
        }
        if (!LocalFlowBridge.isShakeToWakeEnabled(this)) return
        val g = sqrt(e.values[0] * e.values[0] + e.values[1] * e.values[1] + e.values[2] * e.values[2]) / 9.81f
        if (g > 2.2f) {
            // Debounce spikes so a single shake never registers twice.
            if (now - lastShakeMs < SHAKE_DEBOUNCE_MS) return
            if (now - lastShakeMs <= SHAKE_WINDOW_MS) {
                shakeCount += 1
            } else {
                shakeCount = 1
            }
            lastShakeMs = now
            if (shakeCount >= 2) {
                wakeBubble()
            }
        }
    }

    private fun wakeBubble() {
        snoozeWakeRunnable?.let { uiHandler.removeCallbacks(it) }
        snoozeWakeRunnable = null
        unregisterShakeSensor()
        isSnoozed = false
        snoozeUntilMs = 0L
        shakeCount = 0
        lastShakeMs = 0L
        uiHandler.post {
            loadBubblePosition()
            onRustOverlayStatus("idle", 0f, "")
            rootFrame?.visibility = View.VISIBLE
        }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

    override fun onDestroy() {
        super.onDestroy()
        LocalFlowBridge.unregisterOverlayService(this)
        LocalFlowBridge.stopAudioCapture()
        autoResetRunnable?.let { uiHandler.removeCallbacks(it) }
        autoResetRunnable = null
        snoozeWakeRunnable?.let { uiHandler.removeCallbacks(it) }
        snoozeWakeRunnable = null
        cancelStartTimeout()
        unregisterShakeSensor()
        rootFrame?.let {
            try {
                windowManager.removeView(it)
            } catch (_: Throwable) {
            }
        }
        rootFrame = null
    }
}
