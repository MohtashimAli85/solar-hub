package com.mohtashimali.solarhub

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

class BootReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    val action = intent?.action ?: return
    if (action != Intent.ACTION_BOOT_COMPLETED && action != Intent.ACTION_MY_PACKAGE_REPLACED) return
    try {
      SolarWatchService.start(context)
    } catch (error: Exception) {
      Log.w("SolarWatch", "could not start service on boot", error)
    }
    try {
      val launch = Intent(context, MainActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
      context.startActivity(launch)
    } catch (error: Exception) {
      Log.w("SolarWatch", "could not open app on boot", error)
      SolarWatchService.showTapToStart(context)
    }
  }
}
