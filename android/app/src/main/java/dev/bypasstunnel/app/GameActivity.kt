package dev.bypasstunnel.app

import android.annotation.SuppressLint
import android.content.Context
import android.os.Build
import android.os.Bundle
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

class GameActivity : AppCompatActivity() {
    private lateinit var webView: WebView

    private inner class AndroidStore {
        private val prefs = getSharedPreferences("fruit_ninja_save", Context.MODE_PRIVATE)

        @JavascriptInterface
        fun save(data: String) {
            prefs.edit().putString("state", data).apply()
        }

        @JavascriptInterface
        fun load(): String = prefs.getString("state", "").orEmpty()

        @JavascriptInterface
        fun vibrate(ms: Int) {
            val dur = ms.coerceIn(5, 400).toLong()
            runCatching {
                val vibrator = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    (getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as VibratorManager).defaultVibrator
                } else {
                    @Suppress("DEPRECATION")
                    getSystemService(Context.VIBRATOR_SERVICE) as Vibrator
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    vibrator.vibrate(VibrationEffect.createOneShot(dur, VibrationEffect.DEFAULT_AMPLITUDE))
                } else {
                    @Suppress("DEPRECATION")
                    vibrator.vibrate(dur)
                }
            }
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // Keep status bar visible with matching dark background so user sees VPN stays active.
        window.statusBarColor = 0xFF1A0B05.toInt()
        window.navigationBarColor = 0xFF1A0B05.toInt()
        WindowCompat.setDecorFitsSystemWindows(window, true)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }

        webView = WebView(this).apply {
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            setBackgroundColor(getColor(R.color.bg_surface))
            isFocusable = true
            isFocusableInTouchMode = true
            requestFocus()
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = false
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            addJavascriptInterface(AndroidStore(), "AndroidStore")
            webViewClient = object : WebViewClient() {
                override fun shouldInterceptRequest(
                    view: WebView,
                    request: WebResourceRequest,
                ): WebResourceResponse? {
                    val uri = request.url
                    if (uri.host != HOST) return null
                    val rel = uri.path?.trimStart('/').orEmpty().ifEmpty { "index.html" }
                    if (rel.contains("..")) return null
                    val mime = when {
                        rel.endsWith(".html") -> "text/html"
                        rel.endsWith(".js") -> "application/javascript"
                        rel.endsWith(".wasm") -> "application/wasm"
                        rel.endsWith(".css") -> "text/css"
                        rel.endsWith(".png") -> "image/png"
                        rel.endsWith(".svg") -> "image/svg+xml"
                        rel.endsWith(".ttf") -> "font/ttf"
                        else -> "application/octet-stream"
                    }
                    return runCatching {
                        WebResourceResponse(mime, "utf-8", assets.open("game/$rel"))
                    }.getOrNull()
                }
            }
        }
        setContentView(webView)
        webView.loadUrl("https://$HOST/index.html")

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                finish()
            }
        })
    }

    override fun onDestroy() {
        webView.loadUrl("about:blank")
        webView.destroy()
        super.onDestroy()
    }

    companion object {
        private const val HOST = "game.local"
    }
}
