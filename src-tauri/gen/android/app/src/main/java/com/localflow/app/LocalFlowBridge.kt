package com.localflow.app

object LocalFlowBridge {
    @JvmStatic
    external fun nativeUpdateActiveApp(packageName: String, isSensitive: Boolean)

    @JvmStatic
    external fun nativeTakePendingPaste(): String
}
