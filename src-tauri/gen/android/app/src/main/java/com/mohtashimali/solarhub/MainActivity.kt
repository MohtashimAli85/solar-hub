package com.mohtashimali.solarhub

import android.Manifest
import android.content.pm.PackageManager
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    requestAccess()
    requestUnrestrictedBattery()
    initBluetooth()
  }

  override fun onResume() {
    super.onResume()
    SolarWatchService.start(this)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    webView.addJavascriptInterface(PhoneAlertsBridge(applicationContext), "SolarHubAlerts")
  }

  // Without this Android freezes the watch service after a while, which stops schedules and the tank guard.
  private fun requestUnrestrictedBattery() {
    val prefs = getSharedPreferences("solar_watch", MODE_PRIVATE)
    val power = getSystemService(POWER_SERVICE) as PowerManager
    if (prefs.getBoolean("asked_battery", false) || power.isIgnoringBatteryOptimizations(packageName)) return
    prefs.edit().putBoolean("asked_battery", true).apply()
    try {
      startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
    } catch (_: Exception) {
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
