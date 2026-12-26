package com.mohtashimali.solarhub

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.net.wifi.WifiManager
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.webkit.JavascriptInterface
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import org.json.JSONArray
import org.json.JSONObject

/**
 * Keeps watching the inverter while the app is closed. Every few minutes it
 * asks the Rust side (`phone_alerts::check`) what changed and posts each event
 * as a notification. Android requires the ongoing "Watching" notification for
 * this to keep running.
 */
class SolarWatchService : Service() {
  @Volatile private var running = false
  private var worker: Thread? = null
  private var wakeLock: PowerManager.WakeLock? = null
  private var multicastLock: WifiManager.MulticastLock? = null
  private var wifiLock: WifiManager.WifiLock? = null
  private val shownQuestions = HashMap<String, Long>()
  private var lastBringUp = 0L

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    serviceStartedAt = System.currentTimeMillis()
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    createChannels(this)
    val notification = watchingNotification()
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        startForeground(WATCHING_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
      } else {
        startForeground(WATCHING_ID, notification)
      }
    } catch (error: Exception) {
      Log.w(TAG, "couldn't start watching", error)
      stopSelf()
      return START_NOT_STICKY
    }
    holdWifi()
    startWorker()
    if (intent?.action == ACTION_TICK) tickNow()
    return START_STICKY
  }

  override fun onDestroy() {
    running = false
    worker?.interrupt()
    worker = null
    wakeLock?.let { if (it.isHeld) it.release() }
    wakeLock = null
    multicastLock?.let { if (it.isHeld) it.release() }
    multicastLock = null
    wifiLock?.let { if (it.isHeld) it.release() }
    wifiLock = null
    super.onDestroy()
  }

  private fun startWorker() {
    if (worker?.isAlive == true) return
    if (wakeLock == null) {
      val power = getSystemService(Context.POWER_SERVICE) as PowerManager
      wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "SolarHub:watch").apply {
        setReferenceCounted(false)
        acquire()
      }
    }
    if (multicastLock == null) {
      // Lets the phone receive the live readings other Solar Hub devices broadcast on the home Wi-Fi.
      val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
      multicastLock = wifi?.createMulticastLock("SolarHub:live")?.apply {
        setReferenceCounted(false)
        acquire()
      }
    }
    running = true
    worker = Thread({ loop() }, "solar-watch").apply { start() }
  }

  /** Keeps the Wi-Fi up with the screen off, only while this phone runs the automation. */
  @Suppress("DEPRECATION")
  private fun holdWifi() {
    val needed = needsTicks(this)
    val lock = wifiLock ?: (applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager)
      ?.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "SolarHub:automation")
      ?.apply { setReferenceCounted(false) }
      ?.also { wifiLock = it }
      ?: return
    if (needed && !lock.isHeld) lock.acquire()
    if (!needed && lock.isHeld) lock.release()
  }

  private fun tickNow() {
    try {
      wakeAutomation()
    } catch (_: UnsatisfiedLinkError) {
      // the app isn't loaded yet; the check brings it up
    }
    worker?.interrupt()
  }

  private fun loop() {
    while (running) {
      val json = try {
        checkAlerts()
      } catch (_: UnsatisfiedLinkError) {
        ""
      } catch (error: Throwable) {
        Log.w(TAG, "check failed", error)
        ""
      }
      if (json.isEmpty()) bringUpIfDue()
      val ready = json.isNotEmpty() && handle(json)
      val live = ready && JSONObject(json).optBoolean("live", false)
      waitShowingQuestions(if (!ready) RETRY_MS else if (live) LIVE_EVERY_MS else CHECK_EVERY_MS)
    }
  }

  private fun waitShowingQuestions(forMs: Long) {
    val until = SystemClock.elapsedRealtime() + forMs
    try {
      while (running) {
        holdWifi()
        showQuestions()
        val left = until - SystemClock.elapsedRealtime()
        if (left <= 0) return
        Thread.sleep(minOf(left, QUESTIONS_EVERY_MS))
      }
    } catch (_: InterruptedException) {
      // a tick: check again now
    }
  }

  private fun showQuestions() {
    if (!ownControl(this) || !notificationsOn(this)) return
    val questions = try {
      JSONArray(openQuestions())
    } catch (_: UnsatisfiedLinkError) {
      return
    } catch (_: Exception) {
      return
    }
    val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    val open = HashSet<String>()
    for (index in 0 until questions.length()) {
      val question = questions.optJSONObject(index) ?: continue
      val tag = "question:" + question.optString("topic")
      val id = question.optLong("id")
      open.add(tag)
      if (shownQuestions[tag] == id) continue
      shownQuestions[tag] = id
      manager.notify(tag, QUESTION_ID, questionNotification(tag, id, question))
    }
    shownQuestions.keys.filter { it !in open }.forEach {
      manager.cancel(it, QUESTION_ID)
      shownQuestions.remove(it)
    }
  }

  private fun questionNotification(tag: String, id: Long, question: JSONObject): Notification {
    val builder = NotificationCompat.Builder(this, QUESTIONS_CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_solar)
      .setContentTitle(question.optString("title"))
      .setContentText(question.optString("body"))
      .setStyle(NotificationCompat.BigTextStyle().bigText(question.optString("body")))
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setContentIntent(openApp(this))
      .setAutoCancel(true)
    val buttons = question.optJSONArray("buttons") ?: JSONArray()
    for (choice in 0 until buttons.length()) {
      val intent = Intent(this, AnswerReceiver::class.java)
        .setData(Uri.parse("solarhub://answer/$id/$choice"))
        .putExtra(AnswerReceiver.EXTRA_TAG, tag)
        .putExtra(AnswerReceiver.EXTRA_ID, id)
        .putExtra(AnswerReceiver.EXTRA_CHOICE, choice)
      val pending = PendingIntent.getBroadcast(this, 0, intent, PendingIntent.FLAG_IMMUTABLE)
      builder.addAction(0, buttons.optString(choice), pending)
    }
    if (question.optBoolean("open_app")) builder.addAction(0, "Open app", openApp(this))
    return builder.build()
  }

  private fun bringUpIfDue() {
    val now = System.currentTimeMillis()
    if (now - lastBringUp < BRING_UP_EVERY_MS) return
    lastBringUp = now
    bringUp(this)
  }

  private fun handle(json: String): Boolean {
    val check = try {
      JSONObject(json)
    } catch (error: Exception) {
      Log.w(TAG, "bad check result", error)
      return false
    }
    val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    manager.cancel(TAP_ID)
    val timer = check.optBoolean("timer_live", false)
    if (timer != timerLive(this)) setTimerLive(this, timer)
    SolarWidget.save(this, check.optJSONObject("widget"))
    val alerts = check.optJSONArray("alerts") ?: return true
    if (!alertsEnabled(this)) return true
    for (index in 0 until alerts.length()) {
      val alert = alerts.optJSONObject(index) ?: continue
      val notification = NotificationCompat.Builder(this, ALERTS_CHANNEL)
        .setSmallIcon(R.drawable.ic_stat_solar)
        .setContentTitle(alert.optString("title"))
        .setContentText(alert.optString("body"))
        .setStyle(NotificationCompat.BigTextStyle().bigText(alert.optString("body")))
        .setPriority(NotificationCompat.PRIORITY_HIGH)
        .setCategory(NotificationCompat.CATEGORY_STATUS)
        .setContentIntent(openApp(this))
        .setAutoCancel(true)
        .build()
      manager.notify(alert.optString("tag"), ALERT_ID, notification)
    }
    return true
  }

  private fun watchingNotification(): Notification =
    NotificationCompat.Builder(this, WATCHING_CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_solar)
      .setContentTitle("Solar Hub")
      .setContentText("Running in the background")
      .setPriority(NotificationCompat.PRIORITY_MIN)
      .setOngoing(true)
      .setSilent(true)
      .setShowWhen(false)
      .setVisibility(NotificationCompat.VISIBILITY_SECRET)
      .setContentIntent(openApp(this))
      .build()

  private external fun checkAlerts(): String

  private external fun openQuestions(): String

  private external fun wakeAutomation()

  companion object {
    private const val TAG = "SolarWatch"
    private const val WATCHING_CHANNEL = "watching_quiet"
    private const val OLD_WATCHING_CHANNEL = "watching"
    private const val ALERTS_CHANNEL = "alerts"
    private const val QUESTIONS_CHANNEL = "questions"
    const val QUESTION_ID = 4
    private const val QUESTIONS_EVERY_MS = 10 * 1000L
    private const val ACTION_TICK = "com.mohtashimali.solarhub.TICK"
    private const val WATCHING_ID = 1
    private const val ALERT_ID = 2
    private const val TAP_ID = 3
    private const val CHECK_EVERY_MS = 2 * 60 * 1000L
    private const val LIVE_EVERY_MS = 5 * 1000L
    private const val RETRY_MS = 15 * 1000L
    private const val BRING_UP_EVERY_MS = 5 * 60 * 1000L
    const val EXTRA_FROM_BOOT = "from_boot"
    private const val PREFS = "solar_watch"
    private const val ENABLED = "enabled"
    private const val STANDALONE = "standalone"
    private const val ON_ITS_OWN = "on_its_own"
    private const val AUTOMATION = "automation"
    private const val NOTIFICATIONS = "notifications"
    private const val TIMER = "timer_live"
    private const val TIMER_SET_AT = "timer_set_at"
    private const val TIMER_SETTLE_MS = 60 * 1000L
    private const val BOOT_GUARD_MS = 60 * 1000L

    @Volatile var activityAlive = false
    @Volatile private var serviceStartedAt = 0L

    fun isEnabled(context: Context): Boolean =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(ENABLED, false)

    fun automationOn(context: Context): Boolean =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(AUTOMATION, false)

    fun notificationsOn(context: Context): Boolean =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(NOTIFICATIONS, true)

    fun alertsEnabled(context: Context): Boolean = isEnabled(context) && notificationsOn(context)

    fun shouldRun(context: Context): Boolean =
      (isStandalone(context) && automationOn(context)) || alertsEnabled(context) || timerLive(context)

    fun isStandalone(context: Context): Boolean =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(STANDALONE, false)

    fun setEnabled(context: Context, on: Boolean) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(ENABLED, on).apply()
      startIfNeeded(context)
    }

    fun setStandalone(context: Context, on: Boolean) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(STANDALONE, on).apply()
      startIfNeeded(context)
    }

    fun setAutomationOn(context: Context, on: Boolean) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(AUTOMATION, on).apply()
      startIfNeeded(context)
    }

    fun setNotificationsOn(context: Context, on: Boolean) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(NOTIFICATIONS, on).apply()
      startIfNeeded(context)
    }

    /** This phone, not a computer, is the one switching things. */
    fun ownControl(context: Context): Boolean =
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(ON_ITS_OWN, false) && automationOn(context)

    fun setOnItsOwn(context: Context, on: Boolean) {
      context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(ON_ITS_OWN, on).apply()
      startIfNeeded(context)
    }

    fun timerLive(context: Context): Boolean =
      isStandalone(context) && context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(TIMER, false)

    fun needsTicks(context: Context): Boolean = ownControl(context) || timerLive(context)

    fun setTimerLive(context: Context, on: Boolean) {
      val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
      if (!on) {
        // a check that began before the timer was started can't know about it
        if (!prefs.getBoolean(TIMER, false)) return
        if (System.currentTimeMillis() - prefs.getLong(TIMER_SET_AT, 0L) < TIMER_SETTLE_MS) return
      }
      prefs.edit().putBoolean(TIMER, on).putLong(TIMER_SET_AT, System.currentTimeMillis()).apply()
      startIfNeeded(context)
    }

    fun startIfNeeded(context: Context) {
      if (needsTicks(context)) WakeReceiver.schedule(context) else WakeReceiver.cancel(context)
      if (shouldRun(context)) start(context) else stop(context)
    }

    fun tick(context: Context) = start(context, ACTION_TICK)

    fun stop(context: Context) {
      context.stopService(Intent(context, SolarWatchService::class.java))
    }

    fun start(context: Context, action: String? = null) {
      val intent = Intent(context, SolarWatchService::class.java).setAction(action)
      try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
          context.startForegroundService(intent)
        } else {
          context.startService(intent)
        }
      } catch (error: Exception) {
        Log.w(TAG, "couldn't start the watch service", error)
      }
    }

    fun bringUp(context: Context) {
      if (activityAlive) return
      if (System.currentTimeMillis() - serviceStartedAt < BOOT_GUARD_MS) return
      if (!Settings.canDrawOverlays(context)) return
      try {
        context.startActivity(appIntent(context, fromBoot = true))
      } catch (error: Exception) {
        Log.w(TAG, "couldn't open the app in the background", error)
      }
    }

    private fun createChannels(context: Context) {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
      val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
      try {
        manager.deleteNotificationChannel(OLD_WATCHING_CHANNEL)
      } catch (error: Exception) {
        Log.w(TAG, "couldn't remove the old channel", error)
      }
      manager.createNotificationChannel(
        NotificationChannel(WATCHING_CHANNEL, "Running in the background", NotificationManager.IMPORTANCE_MIN).apply {
          description = "Keeps Solar Hub running"
          setSound(null, null)
          enableVibration(false)
          setShowBadge(false)
          lockscreenVisibility = Notification.VISIBILITY_SECRET
        },
      )
      manager.createNotificationChannel(
        NotificationChannel(QUESTIONS_CHANNEL, "Questions", NotificationManager.IMPORTANCE_HIGH).apply {
          description = "Questions about your loads, with buttons to answer"
        },
      )
      manager.createNotificationChannel(
        NotificationChannel(ALERTS_CHANNEL, "Solar alerts", NotificationManager.IMPORTANCE_HIGH).apply {
          description = "Solar starting or stopping, grid changes, battery and inverter problems"
        },
      )
    }

    private fun appIntent(context: Context, fromBoot: Boolean): Intent =
      Intent(context, MainActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        .putExtra(EXTRA_FROM_BOOT, fromBoot)

    private fun openApp(context: Context): PendingIntent {
      return PendingIntent.getActivity(
        context,
        0,
        appIntent(context, fromBoot = false),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
    }
  }
}

/** Lets the Settings page turn the alerts on and off (`window.SolarHubAlerts`). */
class PhoneAlertsBridge(private val context: Context) {
  @JavascriptInterface
  fun isOn(): Boolean = SolarWatchService.isEnabled(context)

  @JavascriptInterface
  fun setOn(on: Boolean) = SolarWatchService.setEnabled(context, on)

  @JavascriptInterface
  fun setStandalone(on: Boolean) = SolarWatchService.setStandalone(context, on)

  @JavascriptInterface
  fun setOnItsOwn(on: Boolean) = SolarWatchService.setOnItsOwn(context, on)

  @JavascriptInterface
  fun setAutomationOn(on: Boolean) = SolarWatchService.setAutomationOn(context, on)

  @JavascriptInterface
  fun setNotificationsOn(on: Boolean) = SolarWatchService.setNotificationsOn(context, on)

  @JavascriptInterface
  fun setTimerLive(on: Boolean) = SolarWatchService.setTimerLive(context, on)

  @JavascriptInterface
  fun canDrawOverlays(): Boolean = android.provider.Settings.canDrawOverlays(context)

  /** What this phone needs granted to keep running on its own. */
  @JavascriptInterface
  fun permissions(): String {
    val power = context.getSystemService(Context.POWER_SERVICE) as PowerManager
    val bluetooth = Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
      context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED
    return JSONObject()
      .put("battery", power.isIgnoringBatteryOptimizations(context.packageName))
      .put("notifications", NotificationManagerCompat.from(context).areNotificationsEnabled())
      .put("overlay", Settings.canDrawOverlays(context))
      .put("bluetooth", bluetooth)
      .toString()
  }

  @JavascriptInterface
  fun grant(permission: String) {
    val app = Uri.parse("package:" + context.packageName)
    val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app)
    val intent = when (permission) {
      "battery" -> Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, app)
      "overlay" -> Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, app)
      "notifications" ->
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
          Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
        } else {
          details
        }
      else -> details
    }
    try {
      context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (error: Exception) {
      Log.w("SolarWatch", "couldn't open the $permission screen", error)
    }
  }

  @JavascriptInterface
  fun requestBatteryOptOut() {
    try {
      val pm = context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager
      if (pm.isIgnoringBatteryOptimizations(context.packageName)) return
      val prefs = context.getSharedPreferences("solar_watch", Context.MODE_PRIVATE)
      if (prefs.getBoolean("battery_opt_asked", false)) return
      prefs.edit().putBoolean("battery_opt_asked", true).apply()
      val intent = android.content.Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
        .setData(android.net.Uri.parse("package:" + context.packageName))
        .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
      context.startActivity(intent)
    } catch (error: Exception) {
      android.util.Log.w("SolarWatch", "battery optimisation request failed", error)
    }
  }

  @JavascriptInterface
  fun requestOverlayPermissionOnce() {
    try {
      if (android.provider.Settings.canDrawOverlays(context)) return
      val prefs = context.getSharedPreferences("solar_watch", Context.MODE_PRIVATE)
      if (prefs.getBoolean("overlay_auto_asked", false)) return
      prefs.edit().putBoolean("overlay_auto_asked", true).apply()
      requestOverlayPermission()
    } catch (error: Exception) {
      android.util.Log.w("SolarWatch", "overlay permission request failed", error)
    }
  }

  @JavascriptInterface
  fun requestOverlayPermission() {
    try {
      if (android.provider.Settings.canDrawOverlays(context)) return
      val intent = android.content.Intent(android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION)
        .setData(android.net.Uri.parse("package:" + context.packageName))
        .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
      context.startActivity(intent)
    } catch (error: Exception) {
      android.util.Log.w("SolarWatch", "overlay permission request failed", error)
    }
  }
}
