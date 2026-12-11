package com.localflow.app

import android.accessibilityservice.AccessibilityService
import android.os.Bundle
import android.text.InputType
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * AccessibilityService providing:
 * - Banking/password field detection (auto-hides Flow Bubble)
 * - Direct text injection into focused editable fields
 */
class LocalFlowAccessibilityService : AccessibilityService() {

    private val blockedPackages = setOf(
        "com.google.android.apps.nbu.paisa.user", // Google Pay
        "in.org.npci.upiapp",                     // BHIM
        "com.paypal.android.p2pmobile",
        "com.x8bit.bitwarden",
        "com.onepassword.android"
    )

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        val ev = event ?: return
        val pkg = ev.packageName?.toString() ?: ""
        val root = rootInActiveWindow
        val focused = root?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)

        val isPasswordOrNumeric = focused?.let { node ->
            node.isPassword ||
                (node.inputType and InputType.TYPE_MASK_CLASS) == InputType.TYPE_CLASS_NUMBER ||
                (node.inputType and InputType.TYPE_MASK_CLASS) == InputType.TYPE_CLASS_PHONE
        } ?: false

        val sensitive = isPasswordOrNumeric || blockedPackages.contains(pkg)
        try {
            LocalFlowBridge.nativeUpdateActiveApp(pkg, sensitive)
        } catch (_: UnsatisfiedLinkError) {
        }

        // Inject pending dictated text if queued from Rust core
        try {
            val pending = LocalFlowBridge.nativeTakePendingPaste()
            if (pending.isNotEmpty() && focused != null && focused.isEditable && !sensitive) {
                val args = Bundle().apply {
                    putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, pending)
                }
                focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
            }
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    override fun onInterrupt() {}
}
