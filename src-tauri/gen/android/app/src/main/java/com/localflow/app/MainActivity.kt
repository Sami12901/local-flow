package com.localflow.app

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.enableEdgeToEdge
import java.io.File
import java.io.FileOutputStream

class MainActivity : TauriActivity() {

  companion object {
    private const val TAG = "MainActivity"
    private const val MAX_SHARED_MEDIA_BYTES = 512L * 1024L * 1024L // 512 MB safety cap
  }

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

  override fun onRequestPermissionsResult(
    requestCode: Int,
    permissions: Array<out String>,
    grantResults: IntArray
  ) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    LocalFlowBridge.onRequestPermissionsResult(requestCode, permissions, grantResults)
  }

  private fun extractSharedStreamUri(intent: Intent): Uri? {
    val extraUri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
    } else {
      @Suppress("DEPRECATION")
      intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
    }
    if (extraUri != null) return extraUri
    val clip = intent.clipData
    if (clip != null && clip.itemCount > 0) {
      return clip.getItemAt(0).uri
    }
    return null
  }

  private fun resolveSharedMediaExtension(mimeType: String?, uri: Uri): String {
    val fromMime = mimeType?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
    val fromUri = uri.lastPathSegment?.substringAfterLast('.', "")
    val candidate = (if (!fromMime.isNullOrBlank()) fromMime else fromUri.orEmpty())
      .lowercase()
      .replace(Regex("[^a-z0-9]"), "")
      .take(8)
    if (candidate.isNotEmpty()) return candidate
    return if (mimeType?.startsWith("video/") == true) "mp4" else "m4a"
  }

  private fun handleSharedMediaIntent(intent: Intent): Boolean {
    if (intent.action != Intent.ACTION_SEND) return false
    val uri = extractSharedStreamUri(intent) ?: return false
    val declaredMime = intent.type
    val resolvedMime = try {
      contentResolver.getType(uri) ?: declaredMime
    } catch (_: Throwable) {
      declaredMime
    }
    val isMedia = resolvedMime?.startsWith("audio/") == true ||
      resolvedMime?.startsWith("video/") == true ||
      declaredMime?.startsWith("audio/") == true ||
      declaredMime?.startsWith("video/") == true
    if (!isMedia) return false

    // Clear action/stream so activity recreation does not re-import the same file.
    intent.removeExtra(Intent.EXTRA_STREAM)
    intent.action = Intent.ACTION_MAIN

    val appCtx = applicationContext
    val ext = resolveSharedMediaExtension(resolvedMime, uri)
    Thread({
      var dest: File? = null
      try {
        val outFile = File(appCtx.cacheDir, "shared_media_${System.currentTimeMillis()}.$ext")
        dest = outFile
        val input = appCtx.contentResolver.openInputStream(uri)
          ?: throw IllegalStateException("Unable to open shared media stream")
        input.use { ins ->
          FileOutputStream(outFile).use { outs ->
            val buf = ByteArray(16 * 1024)
            var total = 0L
            while (true) {
              val read = ins.read(buf)
              if (read <= 0) break
              total += read.toLong()
              if (total > MAX_SHARED_MEDIA_BYTES) {
                throw IllegalStateException("Shared media exceeds 512 MB limit")
              }
              outs.write(buf, 0, read)
            }
            outs.flush()
          }
        }
        LocalFlowBridge.queuePendingSharedMedia(outFile.absolutePath)
        runOnUiThread {
          Toast.makeText(
            this@MainActivity,
            "Media queued for Notetaker import",
            Toast.LENGTH_SHORT
          ).show()
        }
      } catch (t: Throwable) {
        Log.e(TAG, "Failed to copy shared media URI", t)
        try {
          dest?.delete()
        } catch (_: Throwable) {
        }
        runOnUiThread {
          Toast.makeText(
            this@MainActivity,
            "Could not import shared media",
            Toast.LENGTH_SHORT
          ).show()
        }
      }
    }, "local-flow-share-copy").start()
    return true
  }

  private fun handleLaunchIntent(intent: Intent?) {
    if (intent == null) return
    if (handleSharedMediaIntent(intent)) return
    val action = intent.getStringExtra("action") ?: return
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
