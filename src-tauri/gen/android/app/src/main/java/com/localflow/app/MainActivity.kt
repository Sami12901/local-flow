package com.localflow.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat

class MainActivity : TauriActivity() {

  companion object {
    private const val REQ_RUNTIME_PERMS = 1042
  }

  private var askedPermissionsThisLaunch = false

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    window.decorView.post {
      if (!isFinishing && !isDestroyed && !askedPermissionsThisLaunch) {
        askedPermissionsThisLaunch = true
        ensureRuntimePermissions()
      }
    }
  }

  override fun onResume() {
    super.onResume()
    if (Settings.canDrawOverlays(this)) {
      startBubbleService()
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
      try {
        ActivityCompat.requestPermissions(this, missing.toTypedArray(), REQ_RUNTIME_PERMS)
      } catch (_: Throwable) {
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
