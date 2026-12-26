package com.mohtashimali.solarhub

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.os.SystemClock

/**
 * Wakes a phone that runs the automation on its own, or has a timer to end, so
 * the watch service is alive and the engine ticks even after the phone has dozed. Inexact on
 * purpose: it needs no exact-alarm permission.
 */
class WakeReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    if (!SolarWatchService.needsTicks(context)) {
      cancel(context)
      return
    }
    schedule(context)
    val power = context.getSystemService(Context.POWER_SERVICE) as PowerManager
    power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "SolarHub:tick").acquire(AWAKE_MS)
    SolarWatchService.tick(context)
  }

  companion object {
    private const val EVERY_MS = 10 * 60 * 1000L
    private const val AWAKE_MS = 60 * 1000L

    fun schedule(context: Context) {
      val alarms = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
      alarms.setAndAllowWhileIdle(
        AlarmManager.ELAPSED_REALTIME_WAKEUP,
        SystemClock.elapsedRealtime() + EVERY_MS,
        pending(context),
      )
    }

    fun cancel(context: Context) {
      (context.getSystemService(Context.ALARM_SERVICE) as AlarmManager).cancel(pending(context))
    }

    private fun pending(context: Context): PendingIntent = PendingIntent.getBroadcast(
      context,
      0,
      Intent(context, WakeReceiver::class.java),
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )
  }
}
