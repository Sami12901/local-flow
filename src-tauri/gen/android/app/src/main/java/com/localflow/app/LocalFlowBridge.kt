package com.localflow.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean

object LocalFlowBridge {
    private const val REQ_RUNTIME_PERMS = 1042

    @Volatile
    private var activityRef: WeakReference<Activity>? = null

    @Volatile
    private var appContext: Context? = null

    @Volatile
    private var overlayRef: WeakReference<OverlayBubbleService>? = null

    private val mainHandler = Handler(Looper.getMainLooper())
    private val recordingActive = AtomicBoolean(false)
    private var captureThread: Thread? = null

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

    @SuppressLint("MissingPermission")
    @JvmStatic
    fun startAudioCapture(): Boolean {
        val ctx = activityRef?.get() ?: appContext ?: return false
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            requestRuntimePermissions()
            return false
        }
        stopAudioCapture()

        val sampleRate = 16000
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT
        )
        if (minBuf <= 0) return false
        val bufBytes = (minBuf * 2).coerceAtLeast(4096)

        val record = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                sampleRate,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufBytes
            ).takeIf { it.state == AudioRecord.STATE_INITIALIZED }
                ?: AudioRecord(
                    MediaRecorder.AudioSource.MIC,
                    sampleRate,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufBytes
                )
        } catch (_: Throwable) {
            null
        } ?: return false

        if (record.state != AudioRecord.STATE_INITIALIZED) {
            try {
                record.release()
            } catch (_: Throwable) {
            }
            return false
        }

        recordingActive.set(true)
        val t = Thread({
            val shortBuf = ShortArray(640) // 40ms @ 16kHz
            val floatBuf = FloatArray(640)
            try {
                record.startRecording()
                while (recordingActive.get()) {
                    val n = record.read(shortBuf, 0, shortBuf.size)
                    if (n > 0) {
                        for (i in 0 until n) {
                            floatBuf[i] = shortBuf[i] / 32768.0f
                        }
                        try {
                            nativePushAudioSamples(floatBuf, n)
                        } catch (_: UnsatisfiedLinkError) {
                            break
                        }
                    } else if (n < 0) {
                        break
                    }
                }
            } catch (_: Throwable) {
            } finally {
                try {
                    record.stop()
                } catch (_: Throwable) {
                }
                try {
                    record.release()
                } catch (_: Throwable) {
                }
            }
        }, "local-flow-android-mic")
        captureThread = t
        t.start()
        return true
    }

    @JvmStatic
    fun stopAudioCapture() {
        recordingActive.set(false)
        val t = captureThread
        captureThread = null
        if (t != null && t !== Thread.currentThread()) {
            try {
                t.join(250)
            } catch (_: InterruptedException) {
            }
        }
    }

    @JvmStatic
    fun updateOverlayStatus(phase: String, rms: Float, message: String) {
        mainHandler.post {
            overlayRef?.get()?.onRustOverlayStatus(phase, rms, message)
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
        val ctx = activityRef?.get() ?: appContext ?: return "{\"is_android\":true,\"mic\":false,\"notifications\":false,\"overlay\":false}"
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

    @JvmStatic
    fun setOverlayBubbleActive(enabled: Boolean) {
        val ctx = activityRef?.get() ?: appContext ?: return
        try {
            val svcIntent = Intent(ctx, OverlayBubbleService::class.java)
            if (enabled) {
                if (!Settings.canDrawOverlays(ctx)) {
                    openPermissionTarget("overlay")
                    return
                }
                ContextCompat.startForegroundService(ctx, svcIntent)
            } else {
                ctx.stopService(svcIntent)
            }
        } catch (_: Throwable) {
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
