package io.github.mathisadvcpu.mirotel;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.media.projection.MediaProjectionManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.View;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.Switch;
import android.widget.TextView;

import java.io.File;
import java.io.IOException;
import java.util.LinkedHashMap;
import java.util.Map;

public final class MainActivity extends Activity {
    private static final int ASK_CAPTURE = 1;
    private static final int ASK_NOTIFICATIONS = 2;
    private static final int DEFAULT_PORT = 47800;

    /** Adresse « hôte:port » vers nom du PC. */
    private final Map<String, String> found = new LinkedHashMap<>();
    private SharedPreferences prefs;
    private View setup, casting;
    private RadioGroup pcs;
    private EditText address, code;
    private Button connect, updateButton;
    private TextView searching, message, castingTitle, updateStatus;
    private Switch autoUpdate;
    private Updater updater;
    private File readyApk;
    private boolean visible, connecting;
    /** Le seul fil autorisé à chercher ; les précédents s'arrêtent d'eux-mêmes. */
    private volatile Thread searcher;
    private String selected;
    private long session;
    private String sessionPc;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        prefs = getPreferences(MODE_PRIVATE);
        setup = findViewById(R.id.setup);
        casting = findViewById(R.id.casting);
        pcs = findViewById(R.id.pcs);
        address = findViewById(R.id.address);
        code = findViewById(R.id.code);
        connect = findViewById(R.id.connect);
        searching = findViewById(R.id.searching);
        message = findViewById(R.id.message);
        castingTitle = findViewById(R.id.casting_title);
        updateStatus = findViewById(R.id.update_status);
        updateButton = findViewById(R.id.update_button);
        autoUpdate = findViewById(R.id.auto_update);
        Switch keepAwake = findViewById(R.id.keep_awake);

        address.setText(prefs.getString("address", ""));
        keepAwake.setChecked(prefs.getBoolean("awake", true));
        keepAwake.setOnCheckedChangeListener((v, on) -> prefs.edit().putBoolean("awake", on).apply());
        autoUpdate.setChecked(prefs.getBoolean("auto_update", true));
        autoUpdate.setOnCheckedChangeListener((v, on) -> {
            prefs.edit().putBoolean("auto_update", on).apply();
            if (on) updater.check();
        });
        TextWatcher watcher = new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                refresh();
            }
        };
        code.addTextChangedListener(watcher);
        address.addTextChangedListener(watcher);
        code.setOnEditorActionListener((v, action, event) -> {
            if (connect.isEnabled()) connect();
            return true;
        });
        pcs.setOnCheckedChangeListener((group, id) -> {
            View button = group.findViewById(id);
            if (button != null) selected = (String) button.getTag();
            refresh();
        });
        connect.setOnClickListener(v -> connect());
        findViewById(R.id.stop).setOnClickListener(v -> CastService.stop(this));
        updateButton.setOnClickListener(v -> {
            if (readyApk != null) install();
            else updater.check();
        });
        ((TextView) findViewById(R.id.version)).setText(getString(R.string.version, BuildConfig.VERSION_NAME));

        updater = new Updater(this, new Updater.Listener() {
            @Override public void onStatus(String text) {
                updateStatus.setText(text);
            }

            @Override public void onReady(String version, File apk) {
                readyApk = apk;
                updateStatus.setText(getString(R.string.update_ready, version));
                updateButton.setText(R.string.update_install);
                // Jamais pendant une projection : l'installation ferme l'application.
                boolean idle = CastService.activePc == null && session == 0 && !connecting;
                if (visible && idle && autoUpdate.isChecked() && getPackageManager().canRequestPackageInstalls()) {
                    install();
                }
            }
        });
        if (autoUpdate.isChecked()) updater.check();
        CastService.onChange = () -> runOnUiThread(this::refresh);
        refresh();
    }

    @Override protected void onStart() {
        super.onStart();
        visible = true;
        refresh();
        searcher = new Thread(this::searchLoop, "recherche");
        searcher.start();
    }

    @Override protected void onStop() {
        visible = false;
        searcher = null;
        super.onStop();
    }

    @Override protected void onDestroy() {
        CastService.onChange = null;
        if (session != 0) closeSession();
        super.onDestroy();
    }

    private void searchLoop() {
        while (searcher == Thread.currentThread()) {
            if (CastService.activePc == null) {
                useLocalNetwork();
                String result = Native.search(1500);
                runOnUiThread(() -> showPcs(result));
            }
            try {
                Thread.sleep(1500);
            } catch (InterruptedException e) {
                return;
            }
        }
    }

    /**
     * Passe par le Wi-Fi même s'il n'a pas Internet : sinon Android choisit le
     * réseau mobile, qui ne mène pas au PC. Sans Wi-Fi (partage de connexion),
     * on laisse le choix par défaut.
     */
    @SuppressWarnings("deprecation")
    private void useLocalNetwork() {
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        Network local = null;
        for (Network n : manager.getAllNetworks()) {
            NetworkCapabilities c = manager.getNetworkCapabilities(n);
            if (c == null || c.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue;
            if (c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
                    || c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) local = n;
        }
        manager.bindProcessToNetwork(local);
    }

    private void showPcs(String result) {
        Map<String, String> now = new LinkedHashMap<>();
        for (String line : result.split("\n")) {
            String[] p = line.split("\t");
            if (p.length == 3) now.put(p[1] + ":" + p[2], p[0]);
        }
        // Une réponse peut se perdre en Wi-Fi : on ne vide la liste que si tout a changé.
        if (now.isEmpty() || now.equals(found)) return;
        found.clear();
        found.putAll(now);
        if (!found.containsKey(selected)) selected = found.keySet().iterator().next();
        String keep = selected;
        pcs.removeAllViews();
        for (Map.Entry<String, String> pc : found.entrySet()) {
            RadioButton b = new RadioButton(this);
            b.setId(View.generateViewId());
            b.setTag(pc.getKey());
            b.setText(getString(R.string.pc_item, pc.getValue(), pc.getKey().split(":")[0]));
            b.setTextSize(17);
            b.setMinHeight((int) (48 * getResources().getDisplayMetrics().density));
            pcs.addView(b);
            if (pc.getKey().equals(keep)) pcs.check(b.getId());
        }
        refresh();
    }

    private void refresh() {
        String pc = CastService.activePc;
        setup.setVisibility(pc == null ? View.VISIBLE : View.GONE);
        casting.setVisibility(pc == null ? View.GONE : View.VISIBLE);
        if (pc != null) castingTitle.setText(getString(R.string.casting_to, pc));
        searching.setText(found.isEmpty() ? R.string.searching : R.string.choose_pc);
        boolean manual = address.getText().toString().trim().length() > 0;
        connect.setEnabled(!connecting && session == 0 && code.length() == 6 && (manual || selected != null));
        connect.setText(connecting ? R.string.connecting : R.string.connect);
        if (CastService.lastError != null) {
            show(CastService.lastError);
            CastService.lastError = null;
        }
    }

    private void show(String text) {
        message.setText(text);
        message.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    private void connect() {
        String typed = address.getText().toString().trim();
        prefs.edit().putString("address", typed).apply();
        String target = typed.isEmpty() ? selected : typed;
        String name = found.containsKey(target) ? found.get(target) : target;
        int colon = target.lastIndexOf(':');
        String host = colon < 0 ? target : target.substring(0, colon);
        int port;
        try {
            port = colon < 0 ? DEFAULT_PORT : Integer.parseInt(target.substring(colon + 1));
        } catch (NumberFormatException e) {
            show(getString(R.string.bad_address));
            return;
        }
        String typedCode = code.getText().toString();
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(code.getWindowToken(), 0);
        show("");
        connecting = true;
        refresh();
        new Thread(() -> {
            useLocalNetwork();
            long id = Native.connect(host, port, typedCode, Build.MANUFACTURER + " " + Build.MODEL);
            runOnUiThread(() -> connected(id, name));
        }, "connexion").start();
    }

    private void connected(long id, String pc) {
        connecting = false;
        if (id < 0) {
            int[] errors = {R.string.unreachable, R.string.wrong_code, R.string.busy, R.string.bad_version};
            show(getString(errors[(int) -id - 1]));
            if (id == -2) code.setText("");
            refresh();
            return;
        }
        session = id;
        sessionPc = pc;
        if (isDestroyed()) {
            closeSession();
            return;
        }
        refresh();
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                && !prefs.getBoolean("asked_notifications", false)) {
            prefs.edit().putBoolean("asked_notifications", true).apply();
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, ASK_NOTIFICATIONS);
        } else {
            askCapture();
        }
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        // La notification est un confort : on continue même si elle est refusée.
        if (request == ASK_NOTIFICATIONS && session != 0) askCapture();
    }

    private void askCapture() {
        startActivityForResult(getSystemService(MediaProjectionManager.class).createScreenCaptureIntent(), ASK_CAPTURE);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        if (request != ASK_CAPTURE || session == 0) return;
        if (result != RESULT_OK || data == null) {
            closeSession();
            show(getString(R.string.capture_refused));
        } else if (!Native.isOpen(session)) {
            closeSession();
            show(getString(R.string.unreachable));
        } else {
            startForegroundService(new Intent(this, CastService.class)
                    .putExtra(CastService.EXTRA_SESSION, session)
                    .putExtra(CastService.EXTRA_PC, sessionPc)
                    .putExtra(CastService.EXTRA_AWAKE, prefs.getBoolean("awake", true))
                    .putExtra(CastService.EXTRA_CONSENT, data));
            session = 0; // la session appartient maintenant au service
            code.setText("");
        }
        refresh();
    }

    private void closeSession() {
        long id = session;
        session = 0;
        new Thread(() -> Native.close(id)).start();
    }

    private void install() {
        if (!getPackageManager().canRequestPackageInstalls()) {
            updateStatus.setText(R.string.update_permission);
            startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())));
            return;
        }
        try {
            Updater.install(this, readyApk);
        } catch (IOException | RuntimeException e) {
            updateStatus.setText(getString(R.string.update_failed, String.valueOf(e.getMessage())));
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (!Updater.ACTION_STATUS.equals(intent.getAction())) return;
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirm = Build.VERSION.SDK_INT >= 33
                    ? intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class) : legacyConfirm(intent);
            // Cette activité est ouverte aux autres applications : n'accepter que l'installateur d'Android.
            if (confirm != null && readyApk != null && isSystemInstaller(confirm)) startActivity(confirm);
        } else if (status != PackageInstaller.STATUS_SUCCESS) {
            updateStatus.setText(R.string.update_cancelled);
        }
    }

    @SuppressWarnings("deprecation")
    private static Intent legacyConfirm(Intent intent) {
        return intent.getParcelableExtra(Intent.EXTRA_INTENT);
    }

    private boolean isSystemInstaller(Intent confirm) {
        android.content.pm.ResolveInfo r = getPackageManager().resolveActivity(confirm, 0);
        return r != null && (r.activityInfo.applicationInfo.flags & android.content.pm.ApplicationInfo.FLAG_SYSTEM) != 0
                && (confirm.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION)) == 0;
    }
}
