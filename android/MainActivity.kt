package dev.dioxus.main

import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.view.WindowManager
import android.webkit.WebSettings
import android.webkit.WebView

/**
 * UGV C2 console activity.
 *
 * The UI is served from https://dioxus.index.html (a secure context, required for WebRTC),
 * while the C2 backend on the radio LAN speaks plain http:// + ws://. Android blocks that
 * "mixed content" by default, so allow it for this WebView. (Cleartext itself is enabled in
 * the manifest via Dioxus.toml -> [android.application] uses_cleartext_traffic.)
 */
class MainActivity : WryActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Operator console: never let the screen sleep during a mission.
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        // Test builds: allow chrome://inspect from the laptop (USB) to debug the console in the field.
        if ((applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0) {
            WebView.setWebContentsDebuggingEnabled(true)
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        webView.settings.mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
        webView.settings.mediaPlaybackRequiresUserGesture = false
    }
}

/**
 * Build fix: dx 0.7 always generates wry's Kotlin glue in package `dev.dioxus.main`, and wry's
 * Logger.kt reads `BuildConfig.DEBUG` from that package - but Gradle generates BuildConfig in the
 * app namespace (= bundle identifier in Dioxus.toml). Forward to the real one.
 * If you change `identifier` in Dioxus.toml, change the package name below to match.
 */
object BuildConfig {
    @JvmField
    val DEBUG: Boolean = com.vajra.c2console.BuildConfig.DEBUG
}
