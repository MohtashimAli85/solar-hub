package com.mohtashimali.solarhub

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    SolarWatchService.activityAlive = true
    requestAccess()
    initBluetooth()
  }

  override fun onDestroy() {
    SolarWatchService.activityAlive = false
    super.onDestroy()
  }

  override fun onResume() {
    super.onResume()
    SolarWatchService.startIfNeeded(this)
  }


  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    webView.addJavascriptInterface(PhoneAlertsBridge(applicationContext), "SolarHubAlerts")
    if (intent?.getBooleanExtra(SolarWatchService.EXTRA_FROM_BOOT, false) == true) {
      intent?.removeExtra(SolarWatchService.EXTRA_FROM_BOOT)
      moveTaskToBack(true)
    }
  }

  private fun requestAccess() {
    val needed = mutableListOf<String>()
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
      needed += listOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
    } else {
      needed += Manifest.permission.ACCESS_FINE_LOCATION
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      needed += Manifest.permission.POST_NOTIFICATIONS
    }
    val missing = needed.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    if (missing.isNotEmpty()) requestPermissions(missing.toTypedArray(), 1)
  }

  private external fun initBluetooth()
}
