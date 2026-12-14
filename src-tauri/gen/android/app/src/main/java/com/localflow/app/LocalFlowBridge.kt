package com.localflow.app

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import java.lang.ref.WeakReference

object LocalFlowBridge {
    private const val REQ_RUNTIME_PERMS = 1042

    @Volatile
    private var activityRef: WeakReference<Activity>? = null

    @Volatile
    private var appContext: Context? = null

    fun attachActivity(activity: Activity) {
        activityRef = WeakReference(activity)
        appContext = activity.applicationContext
    }

    fun detachActivity(activity: Activity) {
        if (activityRef?.get() === activity) {
            activityRef = null
        }
    }

    @JvmStatic
    external fun nativeUpdateActiveApp(packageName: String, isSensitive: Boolean)

    @JvmStatic
    external fun nativeTakePendingPaste(): String

    @JvmStatic
    external fun nativeQueueAction(action: String)

    @JvmStatic
    fun dispatchAction(action: String) {
        try {
            nativeQueueAction(action)
        } catch (_: UnsatisfiedLinkError) {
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
