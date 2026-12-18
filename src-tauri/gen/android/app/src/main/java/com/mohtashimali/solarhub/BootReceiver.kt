package com.mohtashimali.solarhub

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

class BootReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    val action = intent?.action ?: return
    if (action != Intent.ACTION_BOOT_COMPLETED && action != Intent.ACTION_MY_PACKAGE_REPLACED) return
    if (action == Intent.ACTION_BOOT_COMPLETED && SolarWatchService.shouldRun(context)) {
      try {
        SolarWatchService.bringUp(context)
      } catch (error: Exception) {
        Log.w("SolarWatch", "could not open app on boot", error)
      }
    }
    try {
      SolarWatchService.startIfNeeded(context)
    } catch (error: Exception) {
      Log.w("SolarWatch", "could not start service on boot", error)
    }
  }
}
