// Use a connectedDevice foreground service to retain HID registration in the background.
package io.github.bluekvm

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
import android.os.Build
import android.os.IBinder

class KvmService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            close()
            return START_NOT_STICKY
        }
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, tr("Mac connection"), NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, KvmService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentTitle("bluekvm")
            .setContentText(tr("Keyboard and mouse for Mac"))
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, tr("Quit bluekvm"), stop).build())
            .build()
        goForeground(n)
        return START_NOT_STICKY
    }

    /** Treat removal from recent apps as a quit request. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        Log.i("Removed from recent apps. Disconnecting from Mac.")
        close()
        super.onTaskRemoved(rootIntent)
    }

    private fun close() {
        kvm.stop()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
        sendBroadcast(Intent(ACTION_CLOSED).setPackage(packageName))
    }

    /** Start microphone service mode only with recording permission and a suitable foreground state. */
    private fun goForeground(n: Notification) {
        if (Build.VERSION.SDK_INT < 29) return startForeground(ID, n)
        val link = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        if (Build.VERSION.SDK_INT < 30 || checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            return startForeground(ID, n, link)
        }
        try {
            startForeground(ID, n, link or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        } catch (e: SecurityException) {
            Log.w("background audio: Android denied the microphone service type", e)
            startForeground(ID, n, link)
        }
    }

    companion object {
        private const val CHANNEL = "link"
        private const val ID = 1
        const val ACTION_STOP = "io.github.bluekvm.STOP"
        const val ACTION_CLOSED = "io.github.bluekvm.CLOSED"

        fun start(context: Context) {
            context.startForegroundService(Intent(context, KvmService::class.java))
        }
    }
}
