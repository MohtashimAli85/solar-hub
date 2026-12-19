package com.mohtashimali.solarhub

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.view.View
import android.widget.RemoteViews
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date
import java.util.Locale

/**
 * Home-screen widget showing the expected bill and the units on each meter.
 * `SolarWatchService` saves each check's `bill` with [save]; the widget only
 * draws what was last saved.
 */
class BillWidget : AppWidgetProvider() {
  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    ids.forEach { manager.updateAppWidget(it, render(context)) }
  }

  companion object {
    private const val PREFS = "bill_widget"
    private const val SNAPSHOT = "snapshot"
    private const val SAVED_AT = "saved_at"
    private const val STALE_MS = 30 * 60 * 1000L
    private const val MAX_METERS = 4
    private const val DIM = "#8A9094"
    private const val GREEN = "#4ADE80"

    private val METER_VIEWS = intArrayOf(R.id.bill_meter_1, R.id.bill_meter_2, R.id.bill_meter_3, R.id.bill_meter_4)
    private val UNIT_VIEWS = intArrayOf(R.id.bill_units_1, R.id.bill_units_2, R.id.bill_units_3, R.id.bill_units_4)
    private val NAME_VIEWS = intArrayOf(R.id.bill_name_1, R.id.bill_name_2, R.id.bill_name_3, R.id.bill_name_4)

    /** `bill` is `phone_alerts::BillSnapshot` as JSON; null keeps the last figures. */
    fun save(context: Context, bill: JSONObject?) {
      if (bill != null) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
          .putString(SNAPSHOT, bill.toString())
          .putLong(SAVED_AT, System.currentTimeMillis())
          .apply()
      }
      refresh(context)
    }

    fun refresh(context: Context) {
      val manager = AppWidgetManager.getInstance(context)
      val ids = manager.getAppWidgetIds(ComponentName(context, BillWidget::class.java))
      if (ids.isEmpty()) return
      val views = render(context)
      ids.forEach { manager.updateAppWidget(it, views) }
    }

    private fun render(context: Context): RemoteViews {
      val views = RemoteViews(context.packageName, R.layout.widget_bill)
      val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
      val snapshot = prefs.getString(SNAPSHOT, null)?.let {
        try { JSONObject(it) } catch (_: Exception) { null }
      }
      val savedAt = prefs.getLong(SAVED_AT, 0L)
      val fresh = snapshot != null && System.currentTimeMillis() - savedAt < STALE_MS

      views.setOnClickPendingIntent(R.id.bill_root, openApp(context))
      views.setTextViewText(
        R.id.bill_updated,
        when {
          snapshot == null -> "Open the app"
          !fresh -> "Old · " + time(savedAt)
          else -> time(savedAt)
        },
      )

      val total = number(snapshot, "total")
      views.setTextViewText(R.id.bill_total, total?.let { "~Rs " + String.format(Locale.US, "%,d", Math.round(it)) } ?: "--")
      views.setTextColor(R.id.bill_total, if (fresh) Color.WHITE else Color.parseColor(DIM))
      val until = snapshot?.optString("until").orEmpty()
      views.setTextViewText(R.id.bill_until, if (total != null && until.isNotEmpty()) "expected by $until" else "")

      val meters = snapshot?.optJSONArray("meters")
      for (slot in 0 until MAX_METERS) {
        val meter = meters?.optJSONObject(slot)
        views.setViewVisibility(METER_VIEWS[slot], if (meter == null) View.GONE else View.VISIBLE)
        if (meter == null) continue
        val name = meter.optString("name")
        views.setTextViewText(UNIT_VIEWS[slot], String.format(Locale.US, "%.0f", meter.optDouble("units", 0.0)))
        views.setTextViewText(NAME_VIEWS[slot], if (meter.optBoolean("active", false)) "$name ●" else name)
        views.setTextColor(UNIT_VIEWS[slot], if (fresh) Color.WHITE else Color.parseColor(DIM))
        views.setTextColor(
          NAME_VIEWS[slot],
          if (fresh && meter.optBoolean("active", false)) Color.parseColor(GREEN) else Color.parseColor(DIM),
        )
      }
      val today = number(snapshot, "today_kwh")
      views.setTextViewText(R.id.bill_units_today, today?.let { String.format(Locale.US, "%.1f", it) } ?: "--")
      views.setTextColor(R.id.bill_units_today, if (fresh) Color.WHITE else Color.parseColor(DIM))
      return views
    }

    private fun number(json: JSONObject?, key: String): Double? =
      if (json == null || json.isNull(key)) null else json.optDouble(key).takeIf { !it.isNaN() }

    private fun time(millis: Long): String =
      DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(millis))

    private fun openApp(context: Context): PendingIntent {
      val intent = Intent(context, MainActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
      return PendingIntent.getActivity(
        context, 2, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
    }
  }
}
