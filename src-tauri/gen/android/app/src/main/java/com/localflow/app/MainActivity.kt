package com.localflow.app

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {

  override fun onCreate(savedInstanceState: Bundle?) {
    try {
      enableEdgeToEdge()
    } catch (_: Throwable) {
    }
    LocalFlowBridge.attachActivity(this)
    super.onCreate(savedInstanceState)
  }

  override fun onResume() {
    super.onResume()
    LocalFlowBridge.attachActivity(this)
  }

  override fun onDestroy() {
    LocalFlowBridge.detachActivity(this)
    super.onDestroy()
  }
}
