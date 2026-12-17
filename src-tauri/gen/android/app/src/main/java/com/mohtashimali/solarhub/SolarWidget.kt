package com.mohtashimali.solarhub

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.widget.RemoteViews
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date
import java.util.Locale

/**
 * Home-screen widget showing solar, load, battery and grid. `SolarWatchService`
 * saves each reading with [save]; the widget only draws what was last saved.
 */
class SolarWidget : AppWidgetProvider() {
  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    ids.forEach { manager.updateAppWidget(it, render(context)) }
  }

  companion object {
    private const val PREFS = "solar_widget"
    private const val SNAPSHOT = "snapshot"
    private const val SAVED_AT = "saved_at"
    private const val STALE_MS = 10 * 60 * 1000L
    private const val GREEN = "#4ADE80"
    private const val AMBER = "#FBBF24"
    private const val RED = "#F87171"

    /** `widget` is `phone_alerts::WidgetSnapshot` as JSON; null keeps the last reading. */
    fun save(context: Context, widget: JSONObject?) {
      if (widget != null) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
          .putString(SNAPSHOT, widget.toString())
          .putLong(SAVED_AT, System.currentTimeMillis())
          .apply()
      }
      refresh(context)
    }

    fun refresh(context: Context) {
      val manager = AppWidgetManager.getInstance(context)
      val ids = manager.getAppWidgetIds(ComponentName(context, SolarWidget::class.java))
      if (ids.isEmpty()) return
      val views = render(context)
      ids.forEach { manager.updateAppWidget(it, views) }
    }

    private fun render(context: Context): RemoteViews {
      val views = RemoteViews(context.packageName, R.layout.widget_solar)
      val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
      val snapshot = prefs.getString(SNAPSHOT, null)?.let {
        try { JSONObject(it) } catch (_: Exception) { null }
      }
      val savedAt = prefs.getLong(SAVED_AT, 0L)
      val fresh = snapshot != null && System.currentTimeMillis() - savedAt < STALE_MS &&
        snapshot.optBoolean("online", false)

      views.setOnClickPendingIntent(R.id.widget_root, openApp(context))
      views.setTextViewText(R.id.widget_title, snapshot?.optString("name")?.ifEmpty { null } ?: "Solar Hub")
      views.setTextViewText(
        R.id.widget_updated,
        when {
          snapshot == null -> "Open the app"
          !snapshot.optBoolean("online", false) -> "Offline"
          !fresh -> "Old · " + time(savedAt)
          else -> time(savedAt)
        },
      )

      val soc = number(snapshot, "soc")
      val grid = if (snapshot == null || snapshot.isNull("grid_on")) null else snapshot.optBoolean("grid_on")
      views.setTextViewText(R.id.widget_solar, power(number(snapshot, "pv_w")))
      views.setTextViewText(R.id.widget_load, power(number(snapshot, "load_w")))
      views.setTextViewText(R.id.widget_battery, soc?.let { "${it.toInt()}%" } ?: "--")
      views.setTextViewText(R.id.widget_grid, when (grid) { true -> "On"; false -> "Off"; null -> "--" })

      val dim = Color.parseColor("#8A9094")
      views.setTextColor(R.id.widget_solar, if (fresh && (number(snapshot, "pv_w") ?: 0.0) > 0) Color.parseColor(AMBER) else Color.WHITE)
      views.setTextColor(R.id.widget_load, Color.WHITE)
      views.setTextColor(
        R.id.widget_battery,
        when {
          soc == null -> Color.WHITE
          soc <= 20 -> Color.parseColor(RED)
          soc <= 40 -> Color.parseColor(AMBER)
          else -> Color.parseColor(GREEN)
        },
      )
      views.setTextColor(
        R.id.widget_grid,
        when (grid) { true -> Color.parseColor(GREEN); false -> Color.parseColor(RED); null -> Color.WHITE },
      )
      if (!fresh) {
        listOf(R.id.widget_solar, R.id.widget_load, R.id.widget_battery, R.id.widget_grid)
          .forEach { views.setTextColor(it, dim) }
      }
      return views
    }

    private fun number(json: JSONObject?, key: String): Double? =
      if (json == null || json.isNull(key)) null else json.optDouble(key).takeIf { !it.isNaN() }

    private fun power(watts: Double?): String = when {
      watts == null -> "--"
      watts >= 1000 -> String.format(Locale.US, "%.1f kW", watts / 1000)
      else -> "${watts.toInt()} W"
    }

    private fun time(millis: Long): String =
      DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(millis))

    private fun openApp(context: Context): PendingIntent {
      val intent = Intent(context, MainActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
      return PendingIntent.getActivity(
        context, 1, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
    }
  }
}
