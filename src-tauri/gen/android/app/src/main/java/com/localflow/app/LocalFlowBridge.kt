package com.localflow.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import java.lang.ref.WeakReference
import java.util.ArrayDeque
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.abs

object LocalFlowBridge {
    private const val TAG = "LocalFlowBridge"
    const val REQ_RUNTIME_PERMS = 1042

    const val PREFS_NAME = "local_flow_prefs"
    const val KEY_SHAKE_TO_WAKE = "android_shake_to_wake"
    const val KEY_IME_LANG = "android_ime_lang"
    const val KEY_IME_STYLE = "android_ime_style"
    const val KEY_BUBBLE_RIGHT = "overlay_bubble_right_edge"
    const val KEY_BUBBLE_Y_FRAC = "overlay_bubble_y_fraction"

    private const val ALERT_CHANNEL_ID = "local_flow_alerts"
    private const val SAMPLE_RATE_HZ = 16000
    private const val SILENT_DETECT_MIN_SAMPLES = 24000L // 1.5s @ 16kHz
    private const val SILENT_PEAK_THRESHOLD = 200 // ~-44 dBFS on 16-bit PCM
    private const val MAX_PENDING_MEDIA = 16

    @Volatile
    private var activityRef: WeakReference<Activity>? = null

    @Volatile
    private var appContext: Context? = null

    @Volatile
    private var overlayRef: WeakReference<OverlayBubbleService>? = null

    private val mainHandler = Handler(Looper.getMainLooper())
    private val recordingActive = AtomicBoolean(false)
    private val captureSessionId = AtomicInteger(0)
    private val nextNotificationId = AtomicInteger(200)
    private val audioLock = Any()

    @Volatile
    private var captureThread: Thread? = null

    private var activeAudioManager: AudioManager? = null
    private var activeFocusRequest: Any? = null // AudioFocusRequest on API 26+
    private var hasAudioFocus = false
    private var btScoStarted = false
    private var btCommDeviceSet = false
    private var previousAudioMode: Int? = null

    private val pendingSharedMedia = ArrayDeque<String>()

    private val audioFocusListener = AudioManager.OnAudioFocusChangeListener { focusChange ->
        when (focusChange) {
            AudioManager.AUDIOFOCUS_LOSS -> {
                Log.i(TAG, "Audio focus lost permanently; stopping active capture")
                if (recordingActive.get()) {
                    dispatchOverlayAction("bubble_stop")
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                Log.w(TAG, "Audio focus lost transiently during capture")
            }
            AudioManager.AUDIOFOCUS_GAIN -> {
                Log.d(TAG, "Audio focus regained")
            }
        }
    }

    fun attachActivity(activity: Activity) {
        activityRef = WeakReference(activity)
        appContext = activity.applicationContext
    }

    fun detachActivity(activity: Activity) {
        if (activityRef?.get() === activity) {
            activityRef = null
        }
    }

    fun registerOverlayService(service: OverlayBubbleService) {
        overlayRef = WeakReference(service)
        appContext = service.applicationContext
    }

    fun unregisterOverlayService(service: OverlayBubbleService) {
        if (overlayRef?.get() === service) {
            overlayRef = null
        }
    }

    fun getPrefs(ctx: Context? = null): SharedPreferences? {
        val c = ctx ?: activityRef?.get() ?: appContext ?: return null
        return try {
            c.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        } catch (_: Throwable) {
            null
        }
    }

    @JvmStatic
    fun setShakeToWakeEnabled(enabled: Boolean) {
        try {
            getPrefs()?.edit()?.putBoolean(KEY_SHAKE_TO_WAKE, enabled)?.apply()
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to persist shake-to-wake preference", t)
        }
    }

    @JvmStatic
    fun isShakeToWakeEnabled(ctx: Context? = null): Boolean {
        return try {
            getPrefs(ctx)?.getBoolean(KEY_SHAKE_TO_WAKE, true) ?: true
        } catch (_: Throwable) {
            true
        }
    }

    @JvmStatic
    fun getImeLanguage(ctx: Context? = null): String {
        val raw = try {
            getPrefs(ctx)?.getString(KEY_IME_LANG, "en") ?: "en"
        } catch (_: Throwable) {
            "en"
        }
        return if (raw == "bn") "bn" else "en"
    }

    @JvmStatic
    fun setImeLanguage(lang: String) {
        val normalized = if (lang == "bn") "bn" else "en"
        try {
            getPrefs()?.edit()?.putString(KEY_IME_LANG, normalized)?.apply()
        } catch (_: Throwable) {
        }
        dispatchAction("set_lang:$normalized")
    }

    @JvmStatic
    fun getImeStyle(ctx: Context? = null): String {
        val raw = try {
            getPrefs(ctx)?.getString(KEY_IME_STYLE, "formal") ?: "formal"
        } catch (_: Throwable) {
            "formal"
        }
        return if (raw == "casual") "casual" else "formal"
    }

    @JvmStatic
    fun setImeStyle(style: String) {
        val normalized = if (style == "casual") "casual" else "formal"
        try {
            getPrefs()?.edit()?.putString(KEY_IME_STYLE, normalized)?.apply()
        } catch (_: Throwable) {
        }
        dispatchAction("set_style:$normalized")
    }

    @JvmStatic
    fun queuePendingSharedMedia(path: String) {
        if (path.isBlank()) return
        synchronized(pendingSharedMedia) {
            if (pendingSharedMedia.size >= MAX_PENDING_MEDIA) {
                pendingSharedMedia.removeFirst()
            }
            pendingSharedMedia.addLast(path)
        }
        Log.i(TAG, "Queued shared media for Notetaker: $path")
        dispatchAction("import_shared_media:$path")
    }

    @JvmStatic
    fun takePendingSharedMedia(): String {
        return synchronized(pendingSharedMedia) {
            if (pendingSharedMedia.isEmpty()) "" else pendingSharedMedia.removeFirst()
        }
    }

    @JvmStatic
    fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        if (requestCode != REQ_RUNTIME_PERMS) return
        val summary = permissions.indices.joinToString(", ") { i ->
            val granted = grantResults.getOrNull(i) == PackageManager.PERMISSION_GRANTED
            "${permissions[i]}=$granted"
        }
        Log.i(TAG, "Runtime permissions result: $summary")
        dispatchAction("permissions_updated")
    }

    @JvmStatic
    external fun nativeUpdateActiveApp(packageName: String, isSensitive: Boolean)

    @JvmStatic
    external fun nativeTakePendingPaste(): String

    @JvmStatic
    external fun nativeQueueAction(action: String)

    @JvmStatic
    external fun nativeOverlayAction(action: String)

    @JvmStatic
    external fun nativePushAudioSamples(samples: FloatArray, len: Int)

    @JvmStatic
    fun dispatchAction(action: String) {
        try {
            nativeQueueAction(action)
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    @JvmStatic
    fun dispatchOverlayAction(action: String) {
        try {
            nativeOverlayAction(action)
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    private fun acquireAudioFocusAndBluetooth(ctx: Context) {
        synchronized(audioLock) {
            val am = ctx.applicationContext.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                ?: return
            activeAudioManager = am

            // Request transient audio focus so media pauses/ducks during dictation.
            try {
                val res = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    val attrs = AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build()
                    val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                        .setAudioAttributes(attrs)
                        .setAcceptsDelayedFocusGain(false)
                        .setWillPauseWhenDucked(true)
                        .setOnAudioFocusChangeListener(audioFocusListener, mainHandler)
                        .build()
                    activeFocusRequest = req
                    am.requestAudioFocus(req)
                } else {
                    @Suppress("DEPRECATION")
                    am.requestAudioFocus(
                        audioFocusListener,
                        AudioManager.STREAM_VOICE_CALL,
                        AudioManager.AUDIOFOCUS_GAIN_TRANSIENT
                    )
                }
                hasAudioFocus = (res == AudioManager.AUDIOFOCUS_REQUEST_GRANTED)
                if (!hasAudioFocus) {
                    Log.w(TAG, "Audio focus not granted (result=$res); continuing with capture")
                }
            } catch (t: Throwable) {
                Log.w(TAG, "Failed to request audio focus", t)
                hasAudioFocus = false
            }

            // Safely attempt Bluetooth headset routing, falling back gracefully on any failure.
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    val btDevice = am.availableCommunicationDevices.firstOrNull { dev ->
                        dev.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO ||
                            dev.type == AudioDeviceInfo.TYPE_BLE_HEADSET
                    }
                    if (btDevice != null) {
                        val routed = am.setCommunicationDevice(btDevice)
                        btCommDeviceSet = routed
                        if (routed) {
                            Log.i(TAG, "Routed dictation input to BT device: ${btDevice.productName}")
                        }
                    }
                } else {
                    val inputs = am.getDevices(AudioManager.GET_DEVICES_INPUTS)
                    val hasBtSco = inputs.any { dev ->
                        dev.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO
                    }
                    if (hasBtSco && am.isBluetoothScoAvailableOffCall) {
                        previousAudioMode = am.mode
                        am.mode = AudioManager.MODE_IN_COMMUNICATION
                        @Suppress("DEPRECATION")
                        am.startBluetoothSco()
                        @Suppress("DEPRECATION")
                        am.isBluetoothScoOn = true
                        btScoStarted = true
                        Log.i(TAG, "Started legacy Bluetooth SCO for dictation")
                    }
                }
            } catch (t: Throwable) {
                Log.w(TAG, "Bluetooth SCO routing unavailable; falling back to default mic", t)
                btScoStarted = false
                btCommDeviceSet = false
            }
        }
    }

    private fun releaseAudioFocusAndBluetooth() {
        synchronized(audioLock) {
            val am = activeAudioManager
            if (am != null) {
                if (btCommDeviceSet && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    try {
                        am.clearCommunicationDevice()
                    } catch (t: Throwable) {
                        Log.w(TAG, "Failed to clear BT communication device", t)
                    }
                }
                if (btScoStarted) {
                    try {
                        @Suppress("DEPRECATION")
                        am.isBluetoothScoOn = false
                        @Suppress("DEPRECATION")
                        am.stopBluetoothSco()
                    } catch (t: Throwable) {
                        Log.w(TAG, "Failed to stop legacy Bluetooth SCO", t)
                    }
                    previousAudioMode?.let { prev ->
                        try {
                            am.mode = prev
                        } catch (_: Throwable) {
                        }
                    }
                }
                if (hasAudioFocus) {
                    try {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                            val req = activeFocusRequest as? AudioFocusRequest
                            if (req != null) {
                                am.abandonAudioFocusRequest(req)
                            }
                        } else {
                            @Suppress("DEPRECATION")
                            am.abandonAudioFocus(audioFocusListener)
                        }
                    } catch (t: Throwable) {
                        Log.w(TAG, "Failed to abandon audio focus", t)
                    }
                }
            }
            btCommDeviceSet = false
            btScoStarted = false
            previousAudioMode = null
            hasAudioFocus = false
            activeFocusRequest = null
            activeAudioManager = null
        }
    }

    private fun describeReadError(code: Int): String = when (code) {
        AudioRecord.ERROR_INVALID_OPERATION -> "Microphone read error (invalid state)"
        AudioRecord.ERROR_BAD_VALUE -> "Microphone read error (bad buffer)"
        AudioRecord.ERROR_DEAD_OBJECT -> "Microphone disconnected"
        else -> "Microphone error ($code)"
    }

    @SuppressLint("MissingPermission")
    @JvmStatic
    fun startAudioCapture(): Boolean {
        val ctx = activityRef?.get() ?: appContext ?: return false
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            requestRuntimePermissions()
            updateOverlayStatus("error", 0f, "Grant Microphone permission")
            return false
        }
        stopAudioCapture()

        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT
        )
        if (minBuf <= 0) {
            Log.e(TAG, "AudioRecord.getMinBufferSize failed: $minBuf")
            updateOverlayStatus("error", 0f, "Audio hardware unavailable")
            return false
        }
        val bufBytes = (minBuf * 2).coerceAtLeast(4096)

        val record = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                SAMPLE_RATE_HZ,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufBytes
            ).takeIf { it.state == AudioRecord.STATE_INITIALIZED }
                ?: AudioRecord(
                    MediaRecorder.AudioSource.MIC,
                    SAMPLE_RATE_HZ,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufBytes
                )
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to initialize AudioRecord", t)
            null
        } ?: run {
            updateOverlayStatus("error", 0f, "Unable to open microphone")
            return false
        }

        if (record.state != AudioRecord.STATE_INITIALIZED) {
            try {
                record.release()
            } catch (_: Throwable) {
            }
            updateOverlayStatus("error", 0f, "Microphone failed to initialize")
            return false
        }

        val sessionId = captureSessionId.incrementAndGet()
        acquireAudioFocusAndBluetooth(ctx)
        recordingActive.set(true)

        val t = Thread({
            val shortBuf = ShortArray(640) // 40ms @ 16kHz
            val floatBuf = FloatArray(640)
            var totalSamplesRead = 0L
            var peakAbs = 0
            var silentReported = false
            try {
                record.startRecording()
                if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                    Log.e(TAG, "AudioRecord did not enter RECORDSTATE_RECORDING")
                    recordingActive.set(false)
                    updateOverlayStatus("error", 0f, "Microphone busy or blocked")
                    return@Thread
                }
                // Confirm real capture started before bubble enters recording mode.
                updateOverlayStatus("recording", 0.08f, "Listening…")

                while (recordingActive.get() && captureSessionId.get() == sessionId) {
                    val n = record.read(shortBuf, 0, shortBuf.size)
                    if (n > 0) {
                        var chunkPeak = 0
                        for (i in 0 until n) {
                            val s = shortBuf[i]
                            val a = abs(s.toInt())
                            if (a > chunkPeak) chunkPeak = a
                            floatBuf[i] = s / 32768.0f
                        }
                        if (chunkPeak > peakAbs) {
                            peakAbs = chunkPeak
                        }
                        totalSamplesRead += n.toLong()

                        if (!silentReported &&
                            totalSamplesRead >= SILENT_DETECT_MIN_SAMPLES &&
                            peakAbs < SILENT_PEAK_THRESHOLD
                        ) {
                            silentReported = true
                            Log.w(TAG, "Silent microphone detected (peak=$peakAbs after $totalSamplesRead samples)")
                            updateOverlayStatus("recording", 0f, "Mic seems silent — check input")
                        } else if (silentReported && chunkPeak >= SILENT_PEAK_THRESHOLD) {
                            silentReported = false
                        }

                        try {
                            nativePushAudioSamples(floatBuf, n)
                        } catch (_: UnsatisfiedLinkError) {
                            break
                        }
                    } else if (n < 0) {
                        val errMsg = describeReadError(n)
                        Log.e(TAG, "AudioRecord.read returned $n: $errMsg")
                        recordingActive.set(false)
                        updateOverlayStatus("error", 0f, errMsg)
                        break
                    }
                }
            } catch (t: Throwable) {
                Log.e(TAG, "Audio capture loop crashed", t)
                recordingActive.set(false)
                updateOverlayStatus("error", 0f, "Microphone capture interrupted")
            } finally {
                try {
                    if (record.recordingState == AudioRecord.RECORDSTATE_RECORDING) {
                        record.stop()
                    }
                } catch (_: Throwable) {
                }
                try {
                    record.release()
                } catch (_: Throwable) {
                }
                if (captureSessionId.get() == sessionId) {
                    recordingActive.set(false)
                    releaseAudioFocusAndBluetooth()
                }
            }
        }, "local-flow-android-mic")
        captureThread = t
        t.start()
        return true
    }

    @JvmStatic
    fun stopAudioCapture() {
        captureSessionId.incrementAndGet()
        recordingActive.set(false)
        val t = captureThread
        captureThread = null
        if (t != null && t !== Thread.currentThread()) {
            try {
                t.join(250)
            } catch (_: InterruptedException) {
            }
        }
        releaseAudioFocusAndBluetooth()
    }

    @JvmStatic
    fun updateOverlayStatus(phase: String, rms: Float, message: String) {
        mainHandler.post {
            overlayRef?.get()?.onRustOverlayStatus(phase, rms, message)
        }
    }

    @JvmStatic
    fun postNotification(title: String, body: String) {
        val ctx = activityRef?.get() ?: appContext ?: return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                Log.d(TAG, "Skipping notification: POST_NOTIFICATIONS not granted")
                return
            }
            val nmCompat = NotificationManagerCompat.from(ctx)
            if (!nmCompat.areNotificationsEnabled()) {
                Log.d(TAG, "Skipping notification: notifications disabled by user")
                return
            }
            val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
                ?: return
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    ALERT_CHANNEL_ID,
                    "Local Flow Alerts",
                    NotificationManager.IMPORTANCE_DEFAULT
                ).apply {
                    description = "Dictation, import, and permission alerts from Local Flow"
                }
                nm.createNotificationChannel(ch)
            }
            val launchIntent = PendingIntent.getActivity(
                ctx,
                1,
                Intent(ctx, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                },
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
            val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(ctx, ALERT_CHANNEL_ID)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(ctx)
            }
            val notification = builder
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(Notification.BigTextStyle().bigText(body))
                .setSmallIcon(R.drawable.ic_notification)
                .setContentIntent(launchIntent)
                .setAutoCancel(true)
                .build()
            nm.notify(nextNotificationId.getAndIncrement(), notification)
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to post notification", t)
        }
    }

    @JvmStatic
    fun requestRuntimePermissions() {
        val act = activityRef?.get() ?: return
        act.runOnUiThread {
            try {
                val missing = mutableListOf<String>()
                if (ContextCompat.checkSelfPermission(act, Manifest.permission.RECORD_AUDIO) !=
                    PackageManager.PERMISSION_GRANTED
                ) {
                    missing += Manifest.permission.RECORD_AUDIO
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                    ContextCompat.checkSelfPermission(act, Manifest.permission.POST_NOTIFICATIONS) !=
                    PackageManager.PERMISSION_GRANTED
                ) {
                    missing += Manifest.permission.POST_NOTIFICATIONS
                }
                if (missing.isNotEmpty()) {
                    ActivityCompat.requestPermissions(act, missing.toTypedArray(), REQ_RUNTIME_PERMS)
                }
            } catch (_: Throwable) {
            }
        }
    }

    @JvmStatic
    fun getPermissionStatusJson(): String {
        val ctx = activityRef?.get() ?: appContext
            ?: return "{\"is_android\":true,\"mic\":false,\"notifications\":false,\"overlay\":false}"
        val mic = ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        val notifications = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED
        } else {
            try {
                NotificationManagerCompat.from(ctx).areNotificationsEnabled()
            } catch (_: Throwable) {
                true
            }
        }
        val overlay = try {
            Settings.canDrawOverlays(ctx)
        } catch (_: Throwable) {
            false
        }
        return "{\"is_android\":true,\"mic\":$mic,\"notifications\":$notifications,\"overlay\":$overlay}"
    }

    @JvmStatic
    fun openPermissionTarget(target: String) {
        val ctx = activityRef?.get() ?: appContext ?: return
        try {
            val intent = when (target) {
                "overlay" -> Intent(
                    Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    Uri.parse("package:${ctx.packageName}")
                )
                "ime" -> Intent(Settings.ACTION_INPUT_METHOD_SETTINGS)
                "notifications" -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                        putExtra(Settings.EXTRA_APP_PACKAGE, ctx.packageName)
                    }
                } else {
                    Intent(
                        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.parse("package:${ctx.packageName}")
                    )
                }
                else -> Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.parse("package:${ctx.packageName}")
                )
            }
            if (ctx !is Activity) {
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            ctx.startActivity(intent)
        } catch (_: Throwable) {
        }
    }

    /**
     * JNI-compatible entry point matching `crates/local-flow-platform/src/android.rs` (`(Z)V`).
     * Delegates to [trySetOverlayBubbleActive] and logs/notifies on missing permission.
     */
    @JvmStatic
    fun setOverlayBubbleActive(enabled: Boolean) {
        val ok = trySetOverlayBubbleActive(enabled)
        if (!ok && enabled) {
            Log.w(TAG, "Overlay bubble could not be started (permission missing or service error)")
        }
    }

    /**
     * Real boolean-returning helper for starting/stopping the Floating Flow Bubble.
     * Returns `false` when overlay permission is missing or the service fails to start/stop.
     */
    @JvmStatic
    fun trySetOverlayBubbleActive(enabled: Boolean): Boolean {
        val ctx = activityRef?.get() ?: appContext ?: return false
        return try {
            val svcIntent = Intent(ctx, OverlayBubbleService::class.java)
            if (enabled) {
                if (!Settings.canDrawOverlays(ctx)) {
                    Log.w(TAG, "Cannot start overlay bubble: SYSTEM_ALERT_WINDOW not granted")
                    postNotification(
                        "Overlay permission needed",
                        "Enable 'Display over other apps' to turn on the Floating Flow Bubble."
                    )
                    openPermissionTarget("overlay")
                    return false
                }
                ContextCompat.startForegroundService(ctx, svcIntent)
                true
            } else {
                svcIntent.action = OverlayBubbleService.ACTION_STOP_SERVICE
                ctx.stopService(svcIntent)
                true
            }
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to toggle overlay bubble (enabled=$enabled)", t)
            false
        }
    }

    @JvmStatic
    fun copyToClipboard(text: String) {
        val ctx = activityRef?.get() ?: appContext ?: return
        val runCopy = Runnable {
            try {
                val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cm?.setPrimaryClip(ClipData.newPlainText("Local Flow", text))
            } catch (_: Throwable) {
            }
        }
        val act = activityRef?.get()
        if (act != null) {
            act.runOnUiThread(runCopy)
        } else {
            runCopy.run()
        }
    }
}
