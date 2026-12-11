package com.localflow.app

import android.inputmethodservice.InputMethodService
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout

/**
 * Optional Local Flow Voice Keyboard (IME) fallback for apps restricting Accessibility paste.
 */
class LocalFlowInputMethodService : InputMethodService() {
    override fun onCreateInputView(): View {
        val layout = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(24, 28, 24, 28)
            setBackgroundColor(android.graphics.Color.parseColor("#141513"))
        }

        val micBtn = Button(this).apply {
            text = "🎙 Speak with Local Flow"
            setTextColor(android.graphics.Color.parseColor("#1A1A1A"))
            setBackgroundColor(android.graphics.Color.parseColor("#E8D5FF"))
            setOnClickListener {
                try {
                    val pending = LocalFlowBridge.nativeTakePendingPaste()
                    if (pending.isNotEmpty()) {
                        currentInputConnection?.commitText(pending, 1)
                    }
                } catch (_: UnsatisfiedLinkError) {}
            }
        }
        layout.addView(micBtn)
        return layout
    }
}
