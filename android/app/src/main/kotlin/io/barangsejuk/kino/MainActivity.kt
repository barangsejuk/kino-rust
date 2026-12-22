package io.barangsejuk.kino

import android.annotation.SuppressLint
import android.graphics.Color
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.appcompat.app.AppCompatActivity
import kotlin.concurrent.thread

class MainActivity : AppCompatActivity() {
    private lateinit var webView: WebView

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        webView = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#0b0c10"))
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                mediaPlaybackRequiresUserGesture = false
                mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
                useWideViewPort = true
                loadWithOverviewMode = true
            }
            webViewClient = WebViewClient()
            webChromeClient = object : WebChromeClient() {
                private var customView: View? = null
                override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
                    customView = view
                    view?.let { setContentView(it) }
                }
                override fun onHideCustomView() {
                    customView = null
                    setContentView(webView)
                }
            }
        }
        setContentView(webView)

        val dataDir = filesDir.absolutePath
        thread(start = true) {
            val port = KinoBridge.startServer(dataDir)
            if (port > 0) {
                runOnUiThread {
                    webView.loadUrl("http://127.0.0.1:$port")
                }
            }
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && webView.canGoBack()) {
            webView.goBack()
            return true
        }
        return super.onKeyDown(keyCode, event)
    }
}
