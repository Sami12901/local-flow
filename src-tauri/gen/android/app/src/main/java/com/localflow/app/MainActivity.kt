package com.localflow.app

import android.content.Intent
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {

  override fun onCreate(savedInstanceState: Bundle?) {
    try {
      enableEdgeToEdge()
    } catch (_: Throwable) {
    }
    LocalFlowBridge.attachActivity(this)
    handleLaunchIntent(intent)
    super.onCreate(savedInstanceState)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    handleLaunchIntent(intent)
  }

  private fun handleLaunchIntent(intent: Intent?) {
    val action = intent?.getStringExtra("action") ?: return
    if (action.isNotEmpty()) {
      intent.removeExtra("action")
      LocalFlowBridge.dispatchAction(action)
    }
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
