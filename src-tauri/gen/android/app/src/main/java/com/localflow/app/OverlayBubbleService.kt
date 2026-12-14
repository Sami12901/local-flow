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
import android.os.IBinder
import android.os.VibrationEffect
import android.os.Vibrator
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageView
import kotlin.math.sqrt

/**
 * Floating Flow Bubble service:
 * - Edge-docked capsule/orb when text fields are focused
 * - Tap for hands-free or press-and-hold for push-to-talk
 * - Drag near bottom-center for 10-minute snooze
 * - Shake twice within 1.2s via accelerometer to wake early
 */
class OverlayBubbleService : Service(), SensorEventListener {

    private lateinit var windowManager: WindowManager
    private var bubbleView: FrameLayout? = null
    private var params: WindowManager.LayoutParams? = null
    private var sensorManager: SensorManager? = null

    private var isSnoozed = false
    private var snoozeUntilMs = 0L
    private var lastShakeMs = 0L
    private var shakeCount = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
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
            .setContentText("Tap floating orb to dictate offline")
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
        val density = resources.displayMetrics.density
        val sizePx = (48 * density).toInt()
        val padPx = (11 * density).toInt()

        val container = FrameLayout(this).apply {
            setPadding(padPx, padPx, padPx, padPx)
            elevation = 8 * density
        }
        val bg = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(Color.parseColor("#E6141716"))
            setStroke((1.2f * density).toInt().coerceAtLeast(1), Color.parseColor("#47FFFFFF"))
        }
        container.background = bg

        val icon = ImageView(this).apply {
            setImageResource(R.drawable.flow_mark_light)
            scaleType = ImageView.ScaleType.FIT_CENTER
        }
        container.addView(icon)

        val overlayType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        } else {
            @Suppress("DEPRECATION")
            WindowManager.LayoutParams.TYPE_PHONE
        }

        val lp = WindowManager.LayoutParams(
            sizePx,
            sizePx,
            overlayType,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.END
            x = (14 * density).toInt()
            y = (resources.displayMetrics.heightPixels * 0.45f).toInt()
        }

        var startX = 0
        var startY = 0
        var touchX = 0f
        var touchY = 0f

        container.setOnTouchListener { _, event ->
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
                    lp.x = startX - (event.rawX - touchX).toInt()
                    lp.y = startY + (event.rawY - touchY).toInt()
                    windowManager.updateViewLayout(container, lp)

                    // Bottom-center drag triggers 10-minute snooze
                    val screenH = resources.displayMetrics.heightPixels
                    val screenW = resources.displayMetrics.widthPixels
                    if (event.rawY > screenH * 0.85f &&
                        event.rawX > screenW * 0.35f &&
                        event.rawX < screenW * 0.65f
                    ) {
                        snoozeForTenMinutes()
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    val moved = kotlin.math.abs(event.rawX - touchX) > 12 ||
                        kotlin.math.abs(event.rawY - touchY) > 12
                    if (!moved) {
                        val launch = Intent(this, MainActivity::class.java).apply {
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            putExtra("action", "toggle_dictation")
                        }
                        startActivity(launch)
                    }
                    true
                }
                else -> false
            }
        }

        bubbleView = container
        params = lp
        try {
            windowManager.addView(container, lp)
        } catch (_: Throwable) {
            // Permission SYSTEM_ALERT_WINDOW not yet granted
        }
    }

    private fun snoozeForTenMinutes() {
        isSnoozed = true
        snoozeUntilMs = System.currentTimeMillis() + 10 * 60 * 1000L
        bubbleView?.visibility = View.GONE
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
        bubbleView?.post { bubbleView?.visibility = View.VISIBLE }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

    override fun onDestroy() {
        super.onDestroy()
        sensorManager?.unregisterListener(this)
        bubbleView?.let {
            try {
                windowManager.removeView(it)
            } catch (_: Throwable) {}
        }
    }
}
