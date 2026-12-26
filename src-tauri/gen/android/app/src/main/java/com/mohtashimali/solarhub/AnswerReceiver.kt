package com.mohtashimali.solarhub

import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/** A tap on an answer button. Rust ignores it when the question has gone. */
class AnswerReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent?) {
    val tag = intent?.getStringExtra(EXTRA_TAG) ?: return
    val id = intent.getLongExtra(EXTRA_ID, 0L)
    val choice = intent.getIntExtra(EXTRA_CHOICE, -1)
    (context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager)
      .cancel(tag, SolarWatchService.QUESTION_ID)
    val pending = goAsync()
    Thread {
      try {
        answerQuestion(id, choice)
      } catch (_: UnsatisfiedLinkError) {
        Log.i("SolarWatch", "the app had closed, so the answer was ignored")
      } finally {
        pending.finish()
      }
    }.start()
  }

  private external fun answerQuestion(id: Long, choice: Int)

  companion object {
    const val EXTRA_TAG = "tag"
    const val EXTRA_ID = "id"
    const val EXTRA_CHOICE = "choice"
  }
}
