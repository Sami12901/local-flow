package com.localflow.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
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
import kotlin.math.sqrt

/**
 * Wispr Flow inspired Android Floating Flow Bubble:
 * - Rests cleanly at 56dp along the right/left screen edge (35% down by default).
 * - Tapping expands into an IN-PLACE frosted dark pill ([✕] [Waveform] [✓]) over any app
 *   using native AudioRecord PCM streaming without leaving the user's conversation.
 * - Dragging near bottom-center snoozes for 10 min; double-shake wakes early.
 */
class OverlayBubbleService : Service(), SensorEventListener {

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
    private val uiHandler = Handler(Looper.getMainLooper())
    private var autoResetRunnable: Runnable? = null

    private var currentPhase = "idle"
    private var isSnoozed = false
    private var snoozeUntilMs = 0L
    private var lastShakeMs = 0L
    private var shakeCount = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        LocalFlowBridge.registerOverlayService(this)
        try {
            startForegroundCompat()
            windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
            sensorManager = getSystemService(Context.SENSOR_SERVICE) as? SensorManager
            sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)?.let { accel ->
                sensorManager?.registerListener(this, accel, SensorManager.SENSOR_DELAY_UI)
            }
            createBubble()
        } catch (_: Throwable) {
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            startForegroundCompat()
        } catch (_: Throwable) {
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        stopSelf()
        super.onTaskRemoved(rootIntent)
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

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

    private fun createBubble() {
        val screenW = resources.displayMetrics.widthPixels
        val screenH = resources.displayMetrics.heightPixels
        val orbSize = dp(52)

        val root = FrameLayout(this)

        // Resting 52dp Local Flow Orb
        val orb = FrameLayout(this).apply {
            setPadding(dp(12), dp(12), dp(12), dp(12))
            elevation = dp(8).toFloat()
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.parseColor("#EC141513"))
                setStroke(dp(1).coerceAtLeast(1), Color.parseColor("#55E8D5FF"))
            }
            val icon = ImageView(this@OverlayBubbleService).apply {
                setImageResource(R.drawable.flow_mark_light)
                scaleType = ImageView.ScaleType.FIT_CENTER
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
            setTextColor(Color.parseColor("#FDFBF2"))
            textSize = 14f
            gravity = Gravity.CENTER
            background = pillDrawable("#29FFFFFF", "#22FFFFFF", 18f)
            setOnClickListener {
                LocalFlowBridge.dispatchOverlayAction("bubble_cancel")
            }
        }
        cancelBtn = cancel
        pill.addView(cancel, LinearLayout.LayoutParams(dp(32), dp(32)).apply { marginEnd = dp(8) })

        val wave = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val bars = (0 until 7).map { i ->
            View(this).apply {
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
            setTextColor(Color.parseColor("#1A1A1A"))
            textSize = 15f
            gravity = Gravity.CENTER
            background = pillDrawable("#E8D5FF", "#1A1A1A", 18f)
            setOnClickListener {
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
            x = screenW - orbSize - dp(12)
            y = (screenH * 0.35f).toInt()
        }

        var startX = 0
        var startY = 0
        var touchX = 0f
        var touchY = 0f

        orb.setOnTouchListener { _, event ->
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
                    lp.x = (startX + (event.rawX - touchX).toInt()).coerceIn(dp(6), screenW - orbSize - dp(6))
                    lp.y = (startY + (event.rawY - touchY).toInt()).coerceIn(dp(32), screenH - orbSize - dp(32))
                    try {
                        windowManager.updateViewLayout(root, lp)
                    } catch (_: Throwable) {}

                    if (event.rawY > screenH * 0.85f &&
                        event.rawX > screenW * 0.32f &&
                        event.rawX < screenW * 0.68f
                    ) {
                        snoozeForTenMinutes()
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    val moved = kotlin.math.abs(event.rawX - touchX) > 14 ||
                        kotlin.math.abs(event.rawY - touchY) > 14
                    if (!moved && currentPhase == "idle") {
                        onRustOverlayStatus("recording", 0.25f, "Listening…")
                        LocalFlowBridge.dispatchOverlayAction("bubble_start")
                    } else if (!isSnoozed) {
                        // Snap to nearest screen edge cleanly
                        lp.x = if (lp.x + orbSize / 2 >= screenW / 2) screenW - orbSize - dp(12) else dp(12)
                        try {
                            windowManager.updateViewLayout(root, lp)
                        } catch (_: Throwable) {}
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
        currentPhase = phase
        val screenW = resources.displayMetrics.widthPixels

        when (phase) {
            "recording" -> {
                orb.visibility = View.GONE
                pill.visibility = View.VISIBLE
                pill.background = pillDrawable("#F2141513", "#88E8D5FF")
                cancel.visibility = View.VISIBLE
                wave.visibility = View.VISIBLE
                label.visibility = View.GONE
                done.visibility = View.VISIBLE
                val level = rms.coerceIn(0.08f, 1.0f)
                waveBars.forEachIndexed { idx, bar ->
                    val mult = if (idx == 3) 1.0f else if (idx == 2 || idx == 4) 0.85f else 0.65f
                    val h = dp((5 + (level * 18f * mult)).toInt().coerceIn(4, 22))
                    bar.layoutParams = (bar.layoutParams as LinearLayout.LayoutParams).apply { height = h }
                    bar.requestLayout()
                }
                val w = dp(186)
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
                val w = dp(164)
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
                val w = dp(196)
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
                val w = dp(256).coerceAtMost(screenW - dp(24))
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
                val orbSize = dp(52)
                lp.width = orbSize
                lp.height = orbSize
                lp.x = screenW - orbSize - dp(12)
            }
        }
        try {
            windowManager.updateViewLayout(root, lp)
        } catch (_: Throwable) {
        }
    }

    private fun snoozeForTenMinutes() {
        isSnoozed = true
        snoozeUntilMs = System.currentTimeMillis() + 10 * 60 * 1000L
        rootFrame?.visibility = View.GONE
        val vib = getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            vib?.vibrate(VibrationEffect.createOneShot(60, VibrationEffect.DEFAULT_AMPLITUDE))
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
        val g = sqrt(e.values[0] * e.values[0] + e.values[1] * e.values[1] + e.values[2] * e.values[2]) / 9.81f
        if (g > 2.2f) {
            if (now - lastShakeMs <= 1200L) {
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
        isSnoozed = false
        shakeCount = 0
        rootFrame?.post { rootFrame?.visibility = View.VISIBLE }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

    override fun onDestroy() {
        super.onDestroy()
        LocalFlowBridge.unregisterOverlayService(this)
        LocalFlowBridge.stopAudioCapture()
        autoResetRunnable?.let { uiHandler.removeCallbacks(it) }
        sensorManager?.unregisterListener(this)
        rootFrame?.let {
            try {
                windowManager.removeView(it)
            } catch (_: Throwable) {}
        }
    }
}
