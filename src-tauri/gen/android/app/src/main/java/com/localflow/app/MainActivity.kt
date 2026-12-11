package com.localflow.app

import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    if (Settings.canDrawOverlays(this)) {
      startService(Intent(this, OverlayBubbleService::class.java))
    }
  }
}
