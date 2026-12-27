package io.github.mathisadvcpu.mirotel;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.util.DisplayMetrics;
import android.view.Display;
import android.view.Surface;

/** Garde la projection active quand on quitte l'application. */
public final class CastService extends Service {
    static final String EXTRA_SESSION = "session";
    static final String EXTRA_PC = "pc";
    static final String EXTRA_AWAKE = "awake";
    static final String EXTRA_CONSENT = "consent";
    private static final String ACTION_STOP = "stop";
    private static final String CHANNEL = "projection";

    /** Nom du PC pendant une projection, sinon null. Lu par l'écran principal. */
    static volatile String activePc;
    static volatile String lastError;
    static volatile Runnable onChange;

    private final Handler main = new Handler(Looper.getMainLooper());
    private volatile long session;
    private MediaProjection projection;
    private VirtualDisplay display;
    private Surface surface;
    private DisplayManager displays;
    private WifiManager.WifiLock wifiLock;
    private PowerManager.WakeLock wakeLock;
    /** Depuis Android 14, l'utilisateur peut ne partager qu'une application. */
    private boolean sizeFromCapture;

    private final DisplayManager.DisplayListener rotation = new DisplayManager.DisplayListener() {
        @Override public void onDisplayAdded(int id) {}
        @Override public void onDisplayRemoved(int id) {}
        @Override public void onDisplayChanged(int id) {
            if (id == Display.DEFAULT_DISPLAY && !sizeFromCapture) sendScreenSize();
        }
    };

    static void stop(Context context) {
        context.startService(new Intent(context, CastService.class).setAction(ACTION_STOP));
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || ACTION_STOP.equals(intent.getAction())) {
            if (session != 0) Native.close(session);
            else stopSelf();
            return START_NOT_STICKY;
        }
        if (session != 0) return START_NOT_STICKY;
        session = intent.getLongExtra(EXTRA_SESSION, 0);
        activePc = intent.getStringExtra(EXTRA_PC);
        lastError = null;
        try {
            begin(intent);
        } catch (RuntimeException e) {
            lastError = getString(R.string.capture_refused);
            finish();
        }
        changed();
        return START_NOT_STICKY;
    }

    private void begin(Intent intent) {
        Notification notification = notification();
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION);
        } else {
            startForeground(1, notification);
        }
        Intent consent = Build.VERSION.SDK_INT >= 33
                ? intent.getParcelableExtra(EXTRA_CONSENT, Intent.class)
                : legacyConsent(intent);
        projection = getSystemService(MediaProjectionManager.class).getMediaProjection(Activity.RESULT_OK, consent);
        projection.registerCallback(new MediaProjection.Callback() {
            @Override public void onStop() {
                Native.close(session);
            }

            @Override public void onCapturedContentResize(int width, int height) {
                sizeFromCapture = true;
                Native.resize(session, width, height);
            }
        }, main);

        displays = getSystemService(DisplayManager.class);
        displays.registerDisplayListener(rotation, main);
        sendScreenSize();
        holdLocks(intent.getBooleanExtra(EXTRA_AWAKE, false));

        final long id = session;
        new Thread(() -> {
            String error = Native.stream(id, this);
            main.post(() -> {
                if (error != null) lastError = getString(R.string.stream_failed, error);
                finish();
            });
        }, "projection").start();
    }

    @SuppressWarnings("deprecation")
    private static Intent legacyConsent(Intent intent) {
        return intent.getParcelableExtra(EXTRA_CONSENT);
    }

    /** Écran allumé (atténué) et Wi-Fi à pleine vitesse pendant la projection. */
    @SuppressWarnings("deprecation")
    private void holdLocks(boolean keepScreenOn) {
        int mode = Build.VERSION.SDK_INT >= 29
                ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
        wifiLock = ((WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE))
                .createWifiLock(mode, "MiroTel:projection");
        wifiLock.acquire();
        int level = keepScreenOn ? PowerManager.SCREEN_DIM_WAKE_LOCK : PowerManager.PARTIAL_WAKE_LOCK;
        wakeLock = getSystemService(PowerManager.class).newWakeLock(level, "MiroTel:projection");
        wakeLock.acquire(12 * 60 * 60 * 1000L);
    }

    @SuppressWarnings("deprecation")
    private DisplayMetrics screen() {
        DisplayMetrics m = new DisplayMetrics();
        displays.getDisplay(Display.DEFAULT_DISPLAY).getRealMetrics(m);
        return m;
    }

    private void sendScreenSize() {
        DisplayMetrics m = screen();
        Native.resize(session, m.widthPixels, m.heightPixels);
    }

    /** Appelé par Rust, depuis le fil de projection, à chaque changement d'encodeur. */
    @SuppressWarnings("unused")
    void onSurface(Surface next, int width, int height) {
        if (next == null) {
            if (display != null) display.setSurface(null);
            if (surface != null) surface.release();
            surface = null;
            return;
        }
        surface = next;
        DisplayMetrics m = screen();
        int shortSide = Math.max(1, Math.min(m.widthPixels, m.heightPixels));
        int dpi = Math.max(80, m.densityDpi * Math.min(width, height) / shortSide);
        if (display == null) {
            // Android 14 n'autorise qu'un seul écran virtuel par consentement : on le redimensionne ensuite.
            display = projection.createVirtualDisplay("MiroTel", width, height, dpi,
                    DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, next, null, null);
        } else {
            display.resize(width, height, dpi);
            display.setSurface(next);
        }
    }

    private Notification notification() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                CHANNEL, getString(R.string.channel), NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(this, 1,
                new Intent(this, CastService.class).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_cast)
                .setContentTitle(getString(R.string.casting_to, activePc))
                .setContentIntent(open)
                .setOngoing(true)
                .addAction(new Notification.Action.Builder(null, getString(R.string.stop), stop).build())
                .build();
    }

    private void finish() {
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override public void onDestroy() {
        Native.close(session);
        if (displays != null) displays.unregisterDisplayListener(rotation);
        if (display != null) display.release();
        if (projection != null) projection.stop();
        if (wifiLock != null && wifiLock.isHeld()) wifiLock.release();
        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        activePc = null;
        changed();
        super.onDestroy();
    }

    private static void changed() {
        Runnable r = onChange;
        if (r != null) r.run();
    }
}
