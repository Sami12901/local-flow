package com.localflow.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat

class MainActivity : TauriActivity() {

  companion object {
    private const val REQ_RUNTIME_PERMS = 1042

    init {
      try {
        System.loadLibrary("whisper_lf")
      } catch (_: Throwable) {
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    ensureRuntimePermissions()
    ensureOverlayPermission()
  }

  override fun onResume() {
    super.onResume()
    // Android 14+ requires RECORD_AUDIO granted before starting a microphone foreground service.
    val hasMic = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
      PackageManager.PERMISSION_GRANTED
    if (Settings.canDrawOverlays(this) && hasMic) {
      startBubbleService()
    }
  }

  override fun onRequestPermissionsResult(
    requestCode: Int,
    permissions: Array<out String>,
    grantResults: IntArray
  ) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    if (requestCode == REQ_RUNTIME_PERMS && Settings.canDrawOverlays(this)) {
      val hasMic = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
        PackageManager.PERMISSION_GRANTED
      if (hasMic) {
        startBubbleService()
      }
    }
  }

  private fun ensureRuntimePermissions() {
    val missing = mutableListOf<String>()
    if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) !=
      PackageManager.PERMISSION_GRANTED
    ) {
      missing += Manifest.permission.RECORD_AUDIO
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
      ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
      PackageManager.PERMISSION_GRANTED
    ) {
      missing += Manifest.permission.POST_NOTIFICATIONS
    }
    if (missing.isNotEmpty()) {
      ActivityCompat.requestPermissions(this, missing.toTypedArray(), REQ_RUNTIME_PERMS)
    }
  }

  /**
   * Without SYSTEM_ALERT_WINDOW the floating Flow Bubble never appears, and
   * without an enabled AccessibilityService dictation cannot be pasted into
   * other apps. Both are one-time grants the user must make by hand.
   */
  private fun ensureOverlayPermission() {
    if (!Settings.canDrawOverlays(this)) {
      try {
        startActivity(
          Intent(
            Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
            Uri.parse("package:$packageName")
          ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        )
      } catch (_: Throwable) {
        try {
          startActivity(
            Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION)
              .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
          )
        } catch (_: Throwable) {
        }
      }
    }
  }

  private fun startBubbleService() {
    try {
      val svcIntent = Intent(this, OverlayBubbleService::class.java)
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        startForegroundService(svcIntent)
      } else {
        startService(svcIntent)
      }
    } catch (_: Throwable) {
    }
  }
}
