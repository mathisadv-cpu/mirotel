package io.github.mathisadvcpu.mirotel;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ConnectException;
import java.net.HttpURLConnection;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.net.UnknownHostException;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Locale;

/** Mises à jour depuis les « Releases » GitHub. */
final class Updater {
    static final String ACTION_STATUS = "io.github.mathisadvcpu.mirotel.INSTALL";
    private static final String REPO = "mathisadv-cpu/mirotel";

    interface Listener {
        void onStatus(String text);
        /** Le fichier est téléchargé et vérifié. */
        void onReady(String version, File apk);
    }

    private static final class Release {
        String version, url, sha256;
    }

    private final Context context;
    private final Listener listener;
    private final Handler main = new Handler(Looper.getMainLooper());
    private boolean busy;

    Updater(Context context, Listener listener) {
        this.context = context.getApplicationContext();
        this.listener = listener;
    }

    void check() {
        if (busy) return;
        busy = true;
        listener.onStatus(context.getString(R.string.update_checking));
        new Thread(() -> {
            try {
                Release r = latest();
                if (r == null) {
                    status(context.getString(R.string.update_none));
                } else {
                    File apk = download(r);
                    main.post(() -> listener.onReady(r.version, apk));
                }
            } catch (UnknownHostException | ConnectException | SocketTimeoutException e) {
                status(context.getString(R.string.update_failed, context.getString(R.string.update_offline)));
            } catch (Exception e) {
                status(context.getString(R.string.update_failed, String.valueOf(e.getMessage())));
            } finally {
                main.post(() -> busy = false);
            }
        }, "mise-a-jour").start();
    }

    private void status(String text) {
        main.post(() -> listener.onStatus(text));
    }

    /** Par le réseau qui a Internet, même si la projection passe par un Wi-Fi qui n'en a pas. */
    private HttpURLConnection open(String url) throws IOException {
        Network internet = context.getSystemService(ConnectivityManager.class).getActiveNetwork();
        if (internet == null) throw new IOException(context.getString(R.string.update_offline));
        HttpURLConnection c = (HttpURLConnection) internet.openConnection(new URL(url));
        c.setConnectTimeout(10_000);
        c.setReadTimeout(20_000);
        c.setRequestProperty("User-Agent", "MiroTel");
        return c;
    }

    private Release latest() throws Exception {
        HttpURLConnection c = open("https://api.github.com/repos/" + REPO + "/releases/latest");
        try {
            if (c.getResponseCode() == 404) return null;
            if (c.getResponseCode() != 200) throw new IOException("GitHub : " + c.getResponseCode());
            ByteArrayOutputStream body = new ByteArrayOutputStream();
            try (InputStream in = c.getInputStream()) {
                copy(in, body, 0, null);
            }
            JSONObject json = new JSONObject(new String(body.toByteArray(), StandardCharsets.UTF_8));
            Release r = new Release();
            r.version = json.getString("tag_name").replaceFirst("^v", "");
            if (!isNewer(r.version, BuildConfig.VERSION_NAME)) return null;
            JSONArray assets = json.getJSONArray("assets");
            for (int i = 0; i < assets.length(); i++) {
                JSONObject a = assets.getJSONObject(i);
                if (!a.getString("name").endsWith(".apk")) continue;
                r.url = a.getString("browser_download_url");
                r.sha256 = a.optString("digest").replaceFirst("^sha256:", "").toLowerCase(Locale.ROOT);
            }
            if (r.url == null || !r.url.startsWith("https://github.com/" + REPO + "/releases/download/")
                    || r.sha256.length() != 64) {
                throw new IOException(context.getString(R.string.update_incomplete));
            }
            return r;
        } finally {
            c.disconnect();
        }
    }

    static boolean isNewer(String candidate, String current) {
        String[] a = candidate.split("\\."), b = current.split("\\.");
        for (int i = 0; i < 3; i++) {
            int x = Integer.parseInt(a[i]), y = Integer.parseInt(b[i]);
            if (x != y) return x > y;
        }
        return false;
    }

    private File download(Release r) throws Exception {
        File apk = new File(context.getCacheDir(), "mise-a-jour.apk");
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        HttpURLConnection c = open(r.url);
        try (InputStream in = c.getInputStream(); OutputStream out = new FileOutputStream(apk)) {
            copy(in, new OutputStream() {
                @Override public void write(int b) {
                    throw new UnsupportedOperationException();
                }

                @Override public void write(byte[] b, int off, int len) throws IOException {
                    sha.update(b, off, len);
                    out.write(b, off, len);
                }
            }, c.getContentLength(), r.version);
        } finally {
            c.disconnect();
        }
        StringBuilder hex = new StringBuilder();
        for (byte b : sha.digest()) hex.append(String.format(Locale.ROOT, "%02x", b));
        if (!hex.toString().equals(r.sha256)) {
            if (!apk.delete()) apk.deleteOnExit();
            throw new IOException(context.getString(R.string.update_corrupt));
        }
        return apk;
    }

    private void copy(InputStream in, OutputStream out, long total, String version) throws IOException {
        byte[] buffer = new byte[64 * 1024];
        long done = 0;
        int shown = -1;
        for (int n; (n = in.read(buffer)) > 0; ) {
            out.write(buffer, 0, n);
            done += n;
            int percent = total > 0 ? (int) (done * 100 / total) : 0;
            if (version != null && percent != shown) {
                shown = percent;
                status(context.getString(R.string.update_downloading, version, percent));
            }
        }
    }

    /** Confie l'APK à Android, qui vérifie qu'il est signé par la même clé que l'app installée. */
    static void install(Context context, File apk) throws IOException {
        PackageInstaller installer = context.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params =
                new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(context.getPackageName());
        if (Build.VERSION.SDK_INT >= 31) {
            // Sans question quand Android l'accepte (à partir de la deuxième mise à jour).
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        }
        int id = installer.createSession(params);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            try (InputStream in = new FileInputStream(apk);
                 OutputStream out = session.openWrite("mirotel", 0, apk.length())) {
                byte[] buffer = new byte[64 * 1024];
                for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
                session.fsync(out);
            }
            Intent status = new Intent(context, MainActivity.class).setAction(ACTION_STATUS);
            int flags = PendingIntent.FLAG_UPDATE_CURRENT
                    | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
            session.commit(PendingIntent.getActivity(context, 2, status, flags).getIntentSender());
        }
    }
}
