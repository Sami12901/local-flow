package com.localflow.app

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/**
 * Polished Wispr-inspired Local Flow Voice Keyboard (IME) with Local Flow mark,
 * one-tap dictation launcher, auto-insert on return, paste, backspace, and keyboard switcher.
 */
class LocalFlowInputMethodService : InputMethodService() {
    private var statusText: TextView? = null

    private fun pillBg(fillHex: String, strokeHex: String, radiusDp: Float = 24f): GradientDrawable {
        val d = resources.displayMetrics.density
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusDp * d
            setColor(Color.parseColor(fillHex))
            setStroke((1f * d).toInt().coerceAtLeast(1), Color.parseColor(strokeHex))
        }
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        try {
            val pending = LocalFlowBridge.nativeTakePendingPaste()
            if (pending.isNotEmpty()) {
                currentInputConnection?.commitText(pending, 1)
                statusText?.text = "Transcript inserted ✓"
                return
            }
        } catch (_: UnsatisfiedLinkError) {
        }
        statusText?.text = "Tap Speak to dictate 100% locally"
    }

    override fun onCreateInputView(): View {
        val d = resources.displayMetrics.density
        val dp = { v: Int -> (v * d).toInt() }

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(12), dp(14), dp(16))
            setBackgroundColor(Color.parseColor("#141513"))
        }

        // Top editorial row: Local Flow logo + status + switcher
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(10))
        }

        val logo = ImageView(this).apply {
            setImageResource(R.drawable.flow_mark_light)
            scaleType = ImageView.ScaleType.FIT_CENTER
        }
        val logoLp = LinearLayout.LayoutParams(dp(22), dp(22)).apply {
            marginEnd = dp(8)
        }
        topBar.addView(logo, logoLp)

        val brand = TextView(this).apply {
            text = "Local Flow"
            setTextColor(Color.parseColor("#F7F4EA"))
            textSize = 14f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        }
        topBar.addView(brand)

        val status = TextView(this).apply {
            text = "Tap Speak to dictate"
            setTextColor(Color.parseColor("#A9A497"))
            textSize = 11.5f
            gravity = Gravity.END
            setPadding(dp(8), 0, 0, 0)
        }
        statusText = status
        topBar.addView(status, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        root.addView(topBar)

        // Action pill row: Speak Hero Pill | Paste | Backspace | Switch Keyboard
        val controls = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        val speakBtn = Button(this).apply {
            text = "Tap to Speak"
            isAllCaps = false
            setTextColor(Color.parseColor("#1A1A1A"))
            textSize = 14f
            typeface = Typeface.DEFAULT_BOLD
            background = pillBg("#E8D5FF", "#1A1A1A", 24f)
            setPadding(dp(16), dp(10), dp(16), dp(10))
            setOnClickListener {
                try {
                    val pending = LocalFlowBridge.nativeTakePendingPaste()
                    if (pending.isNotEmpty()) {
                        currentInputConnection?.commitText(pending, 1)
                        statusText?.text = "Transcript inserted ✓"
                        return@setOnClickListener
                    }
                } catch (_: UnsatisfiedLinkError) {
                }
                val launch = Intent(this@LocalFlowInputMethodService, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    putExtra("action", "toggle_dictation")
                }
                startActivity(launch)
            }
        }
        val speakLp = LinearLayout.LayoutParams(0, dp(48), 1f).apply {
            marginEnd = dp(8)
        }
        controls.addView(speakBtn, speakLp)

        val pasteBtn = Button(this).apply {
            text = "Paste"
            isAllCaps = false
            setTextColor(Color.parseColor("#F7F4EA"))
            textSize = 12.5f
            background = pillBg("#22241F", "#38FFFFFF", 16f)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setOnClickListener {
                var textToInsert = ""
                try {
                    textToInsert = LocalFlowBridge.nativeTakePendingPaste()
                } catch (_: UnsatisfiedLinkError) {
                }
                if (textToInsert.isEmpty()) {
                    val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    val clip = cm?.primaryClip
                    if (clip != null && clip.itemCount > 0) {
                        textToInsert = clip.getItemAt(0).coerceToText(this@LocalFlowInputMethodService).toString()
                    }
                }
                if (textToInsert.isNotEmpty()) {
                    currentInputConnection?.commitText(textToInsert, 1)
                    statusText?.text = "Pasted ✓"
                } else {
                    statusText?.text = "Nothing to paste yet"
                }
            }
        }
        controls.addView(pasteBtn, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(48)).apply {
            marginEnd = dp(6)
        })

        val delBtn = Button(this).apply {
            text = "⌫"
            setTextColor(Color.parseColor("#F7F4EA"))
            textSize = 15f
            background = pillBg("#22241F", "#38FFFFFF", 16f)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setOnClickListener {
                currentInputConnection?.deleteSurroundingText(1, 0)
            }
        }
        controls.addView(delBtn, LinearLayout.LayoutParams(dp(48), dp(48)).apply {
            marginEnd = dp(6)
        })

        val switchBtn = Button(this).apply {
            text = "⌨"
            setTextColor(Color.parseColor("#D8B4FE"))
            textSize = 16f
            background = pillBg("#1E201C", "#44D8B4FE", 16f)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setOnClickListener {
                val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                imm?.showInputMethodPicker()
            }
        }
        controls.addView(switchBtn, LinearLayout.LayoutParams(dp(48), dp(48)))

        root.addView(controls)
        return root
    }
}
