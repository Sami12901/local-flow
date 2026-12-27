package com.localflow.app

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.PorterDuff
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.text.TextUtils
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/**
 * Compact Wispr-inspired Local Flow Voice Keyboard (IME):
 * - Password/PIN-field safety: NEVER auto-commits pending transcripts into sensitive fields.
 * - `Tap to Speak` always starts dictation cleanly (never hijacked by stale pending paste).
 * - Persisted `EN / বাংলা` language pill, `Formal / Casual` style pill, compact utility row
 *   (`.`/`।`, `,`, `Space`, `Enter`, `⌫`, `⌨`), system light/dark theme, and full accessibility labels.
 */
class LocalFlowInputMethodService : InputMethodService() {
    private var rootView: LinearLayout? = null
    private var logoView: ImageView? = null
    private var brandView: TextView? = null
    private var statusText: TextView? = null
    private var speakBtn: Button? = null
    private var pasteBtn: Button? = null
    private var langBtn: Button? = null
    private var styleBtn: Button? = null
    private var punctBtn: Button? = null
    private var commaBtn: Button? = null
    private var spaceBtn: Button? = null
    private var enterBtn: Button? = null
    private var delBtn: Button? = null
    private var switchBtn: Button? = null

    private var isSensitiveField = false
    private var currentLang = "en"
    private var currentStyle = "formal"

    private fun isDarkMode(): Boolean {
        val mode = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return mode == Configuration.UI_MODE_NIGHT_YES
    }

    private fun pillBg(fillHex: String, strokeHex: String, radiusDp: Float = 24f): GradientDrawable {
        val d = resources.displayMetrics.density
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusDp * d
            setColor(Color.parseColor(fillHex))
            setStroke((1f * d).toInt().coerceAtLeast(1), Color.parseColor(strokeHex))
        }
    }

    private fun isPasswordOrPinField(info: EditorInfo?): Boolean {
        if (info == null) return false
        val inputType = info.inputType
        val klass = inputType and EditorInfo.TYPE_MASK_CLASS
        val variation = inputType and EditorInfo.TYPE_MASK_VARIATION
        if (klass == EditorInfo.TYPE_CLASS_TEXT) {
            return variation == EditorInfo.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == EditorInfo.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                variation == EditorInfo.TYPE_TEXT_VARIATION_WEB_PASSWORD
        }
        if (klass == EditorInfo.TYPE_CLASS_NUMBER) {
            return variation == EditorInfo.TYPE_NUMBER_VARIATION_PASSWORD
        }
        return false
    }

    private fun syncLanguageAndStyleUi() {
        val isBn = currentLang == "bn"
        langBtn?.apply {
            text = if (isBn) "বাংলা" else "EN"
            contentDescription = if (isBn) {
                "Language: Bangla. Tap to switch to English"
            } else {
                "Language: English. Tap to switch to Bangla"
            }
        }
        punctBtn?.apply {
            text = if (isBn) "।" else "."
            contentDescription = if (isBn) "Insert Bangla danda" else "Insert period"
        }
        val isCasual = currentStyle == "casual"
        styleBtn?.apply {
            text = if (isCasual) "Casual" else "Formal"
            contentDescription = if (isCasual) {
                "Style: Casual. Tap to switch to Formal"
            } else {
                "Style: Formal. Tap to switch to Casual"
            }
        }
    }

    private fun applyTheme() {
        val dark = isDarkMode()
        val bgHex = if (dark) "#141513" else "#F4F3EC"
        val textHex = if (dark) "#F7F4EA" else "#1A1A18"
        val mutedHex = if (dark) "#A9A497" else "#666257"
        val keyFillHex = if (dark) "#22241F" else "#FFFFFF"
        val keyStrokeHex = if (dark) "#38FFFFFF" else "#261A1A18"
        val chipFillHex = if (dark) "#1E201C" else "#ECEAE0"
        val chipStrokeHex = if (dark) "#44D8B4FE" else "#336D28D9"
        val chipTextHex = if (dark) "#D8B4FE" else "#5B21B6"
        val speakFillHex = if (dark) "#E8D5FF" else "#E8D5FF"
        val speakStrokeHex = if (dark) "#1A1A1A" else "#6D28D9"
        val speakTextHex = "#1A1A1A"

        rootView?.setBackgroundColor(Color.parseColor(bgHex))
        brandView?.setTextColor(Color.parseColor(textHex))
        statusText?.setTextColor(Color.parseColor(mutedHex))

        logoView?.let { logo ->
            if (dark) {
                logo.clearColorFilter()
            } else {
                logo.setColorFilter(Color.parseColor("#1A1A18"), PorterDuff.Mode.SRC_IN)
            }
        }

        speakBtn?.apply {
            setTextColor(Color.parseColor(speakTextHex))
            background = pillBg(speakFillHex, speakStrokeHex, 24f)
        }
        pasteBtn?.apply {
            setTextColor(Color.parseColor(textHex))
            background = pillBg(keyFillHex, keyStrokeHex, 16f)
        }
        langBtn?.apply {
            setTextColor(Color.parseColor(chipTextHex))
            background = pillBg(chipFillHex, chipStrokeHex, 16f)
        }
        styleBtn?.apply {
            setTextColor(Color.parseColor(textHex))
            background = pillBg(chipFillHex, keyStrokeHex, 16f)
        }
        listOf(punctBtn, commaBtn, spaceBtn, enterBtn, delBtn).forEach { btn ->
            btn?.apply {
                setTextColor(Color.parseColor(textHex))
                background = pillBg(keyFillHex, keyStrokeHex, 12f)
            }
        }
        switchBtn?.apply {
            setTextColor(Color.parseColor(chipTextHex))
            background = pillBg(chipFillHex, chipStrokeHex, 12f)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applyTheme()
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        currentLang = LocalFlowBridge.getImeLanguage(this)
        currentStyle = LocalFlowBridge.getImeStyle(this)
        isSensitiveField = isPasswordOrPinField(info)
        syncLanguageAndStyleUi()
        applyTheme()

        try {
            LocalFlowBridge.nativeUpdateActiveApp(info?.packageName ?: "", isSensitiveField)
        } catch (_: UnsatisfiedLinkError) {
        }

        // Security fix: NEVER auto-commit pending transcripts into password or PIN fields.
        if (isSensitiveField) {
            statusText?.text = "Password field — auto-paste paused"
            return
        }

        try {
            val pending = LocalFlowBridge.nativeTakePendingPaste()
            if (pending.isNotEmpty()) {
                currentInputConnection?.commitText(pending, 1)
                statusText?.text = "Transcript inserted ✓"
                return
            }
        } catch (_: UnsatisfiedLinkError) {
        }
        statusText?.text = "Tap Speak to dictate offline"
    }

    override fun onCreateInputView(): View {
        val d = resources.displayMetrics.density
        val dp = { v: Int -> (v * d).toInt() }

        currentLang = LocalFlowBridge.getImeLanguage(this)
        currentStyle = LocalFlowBridge.getImeStyle(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(10), dp(10), dp(10), dp(14))
        }
        rootView = root

        // Row 1: Local Flow mark + brand + compact status
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), 0, dp(2), dp(8))
        }

        val logo = ImageView(this).apply {
            setImageResource(R.drawable.flow_mark_light)
            scaleType = ImageView.ScaleType.FIT_CENTER
            contentDescription = "Local Flow"
        }
        logoView = logo
        topBar.addView(logo, LinearLayout.LayoutParams(dp(20), dp(20)).apply {
            marginEnd = dp(6)
        })

        val brand = TextView(this).apply {
            text = "Local Flow"
            textSize = 13.5f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        }
        brandView = brand
        topBar.addView(brand)

        val status = TextView(this).apply {
            text = "Tap Speak to dictate offline"
            textSize = 11f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.END
            setPadding(dp(8), 0, 0, 0)
        }
        statusText = status
        topBar.addView(status, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        root.addView(topBar)

        // Row 2: Hero Speak pill | Paste | EN/বাংলা | Style (Formal/Casual)
        val controls = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(8))
        }

        val speak = Button(this).apply {
            text = "Tap to Speak"
            contentDescription = "Start voice dictation with Local Flow"
            isAllCaps = false
            textSize = 13.5f
            typeface = Typeface.DEFAULT_BOLD
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setOnClickListener {
                // Always initiate dictation cleanly — never hijack with stale pending paste.
                val launch = Intent(this@LocalFlowInputMethodService, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    putExtra("action", "toggle_dictation")
                    putExtra("ime_lang", currentLang)
                    putExtra("ime_style", currentStyle)
                }
                startActivity(launch)
            }
        }
        speakBtn = speak
        controls.addView(speak, LinearLayout.LayoutParams(0, dp(46), 1f).apply {
            marginEnd = dp(6)
        })

        val paste = Button(this).apply {
            text = "Paste"
            contentDescription = "Paste pending transcript or clipboard text"
            isAllCaps = false
            textSize = 12f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(10), dp(8), dp(10), dp(8))
            setOnClickListener {
                var textToInsert = ""
                if (!isSensitiveField) {
                    try {
                        textToInsert = LocalFlowBridge.nativeTakePendingPaste()
                    } catch (_: UnsatisfiedLinkError) {
                    }
                }
                if (textToInsert.isEmpty()) {
                    val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    val clip = cm?.primaryClip
                    if (clip != null && clip.itemCount > 0) {
                        textToInsert = clip.getItemAt(0)
                            .coerceToText(this@LocalFlowInputMethodService)
                            .toString()
                    }
                }
                if (textToInsert.isNotEmpty()) {
                    currentInputConnection?.commitText(textToInsert, 1)
                    statusText?.text = "Pasted ✓"
                } else {
                    statusText?.text = if (isSensitiveField) {
                        "Password field — auto-paste paused"
                    } else {
                        "Nothing to paste yet"
                    }
                }
            }
        }
        pasteBtn = paste
        controls.addView(paste, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(46)).apply {
            marginEnd = dp(6)
        })

        val lang = Button(this).apply {
            isAllCaps = false
            textSize = 12f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(10), dp(8), dp(10), dp(8))
            setOnClickListener {
                currentLang = if (currentLang == "bn") "en" else "bn"
                LocalFlowBridge.setImeLanguage(currentLang)
                syncLanguageAndStyleUi()
                statusText?.text = if (currentLang == "bn") "Language: বাংলা" else "Language: English"
            }
        }
        langBtn = lang
        controls.addView(lang, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(46)).apply {
            marginEnd = dp(6)
        })

        val style = Button(this).apply {
            isAllCaps = false
            textSize = 11.5f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(9), dp(8), dp(9), dp(8))
            setOnClickListener {
                currentStyle = if (currentStyle == "casual") "formal" else "casual"
                LocalFlowBridge.setImeStyle(currentStyle)
                syncLanguageAndStyleUi()
                statusText?.text = if (currentStyle == "casual") "Style: Casual" else "Style: Formal"
            }
        }
        styleBtn = style
        controls.addView(style, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(46)))

        root.addView(controls)

        // Row 3: Compact utility row: . / । | , | Space | Enter | ⌫ | ⌨
        val utilityRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        val punct = Button(this).apply {
            isAllCaps = false
            textSize = 16f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener {
                val ch = if (currentLang == "bn") "।" else "."
                currentInputConnection?.commitText(ch, 1)
            }
        }
        punctBtn = punct
        utilityRow.addView(punct, LinearLayout.LayoutParams(dp(40), dp(40)).apply {
            marginEnd = dp(5)
        })

        val comma = Button(this).apply {
            text = ","
            contentDescription = "Insert comma"
            isAllCaps = false
            textSize = 16f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener {
                currentInputConnection?.commitText(",", 1)
            }
        }
        commaBtn = comma
        utilityRow.addView(comma, LinearLayout.LayoutParams(dp(40), dp(40)).apply {
            marginEnd = dp(5)
        })

        val space = Button(this).apply {
            text = "Space"
            contentDescription = "Space"
            isAllCaps = false
            textSize = 12.5f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(10), dp(4), dp(10), dp(4))
            setOnClickListener {
                currentInputConnection?.commitText(" ", 1)
            }
        }
        spaceBtn = space
        utilityRow.addView(space, LinearLayout.LayoutParams(0, dp(40), 1f).apply {
            marginEnd = dp(5)
        })

        val enter = Button(this).apply {
            text = "↵"
            contentDescription = "Enter"
            isAllCaps = false
            textSize = 16f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener {
                val ic = currentInputConnection ?: return@setOnClickListener
                val info = currentInputEditorInfo
                val imeAction = (info?.imeOptions ?: 0) and EditorInfo.IME_MASK_ACTION
                val noEnterAction = ((info?.imeOptions ?: 0) and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0
                val handled = !noEnterAction && (
                    imeAction == EditorInfo.IME_ACTION_GO ||
                        imeAction == EditorInfo.IME_ACTION_SEARCH ||
                        imeAction == EditorInfo.IME_ACTION_SEND ||
                        imeAction == EditorInfo.IME_ACTION_NEXT ||
                        imeAction == EditorInfo.IME_ACTION_DONE
                    ) && ic.performEditorAction(imeAction)
                if (!handled) {
                    sendDownUpKeyEvents(KeyEvent.KEYCODE_ENTER)
                }
            }
        }
        enterBtn = enter
        utilityRow.addView(enter, LinearLayout.LayoutParams(dp(44), dp(40)).apply {
            marginEnd = dp(5)
        })

        val del = Button(this).apply {
            text = "⌫"
            contentDescription = "Backspace"
            isAllCaps = false
            textSize = 15f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener {
                val ic = currentInputConnection ?: return@setOnClickListener
                val selected = ic.getSelectedText(0)
                if (selected.isNullOrEmpty()) {
                    ic.deleteSurroundingText(1, 0)
                } else {
                    ic.commitText("", 1)
                }
            }
        }
        delBtn = del
        utilityRow.addView(del, LinearLayout.LayoutParams(dp(44), dp(40)).apply {
            marginEnd = dp(5)
        })

        val switcher = Button(this).apply {
            text = "⌨"
            contentDescription = "Switch keyboard"
            isAllCaps = false
            textSize = 16f
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener {
                val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                imm?.showInputMethodPicker()
            }
        }
        switchBtn = switcher
        utilityRow.addView(switcher, LinearLayout.LayoutParams(dp(44), dp(40)))

        root.addView(utilityRow)

        syncLanguageAndStyleUi()
        applyTheme()
        return root
    }
}
