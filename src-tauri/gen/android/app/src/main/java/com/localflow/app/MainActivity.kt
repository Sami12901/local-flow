package com.localflow.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    ensureOverlayPermission()
  }

  override fun onResume() {
    super.onResume()
    // The bubble service can only start once "Display over other apps" is granted.
    if (Settings.canDrawOverlays(this)) {
      startBubbleService()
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
      startService(Intent(this, OverlayBubbleService::class.java))
    } catch (_: Throwable) {
    }
  }
}
