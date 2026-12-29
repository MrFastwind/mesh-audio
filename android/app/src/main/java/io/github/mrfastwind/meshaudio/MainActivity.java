package io.github.mrfastwind.meshaudio;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.view.Menu;
import android.view.MenuItem;
import android.view.View;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.Spinner;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

public final class MainActivity extends Activity {
    private static final int REQ_PERMISSIONS = 100;
    private static final int REQ_MEDIA_PROJECTION = 101;
    private static final String PREFS = "mesh_audio";
    private static final String[] LOG_LEVELS = {"ERROR", "WARN", "INFO", "DEBUG", "TRACE"};

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final ServiceConnection serviceConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder binder) {
            service = ((MeshAudioService.LocalBinder) binder).getService();
            serviceBound = true;
            if (prefs != null && prefs.getBoolean("autoStart", false)
                    && service != null && !service.isRunning()) {
                logger.log(AppLogger.INFO, "ui", "auto-start on app open");
                startFromPrefs();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            service = null;
            serviceBound = false;
        }
    };

    private AppLogger logger;
    private SharedPreferences prefs;
    private WebView webView;
    private MeshAudioService service;
    private boolean serviceBound = false;
    private EngineRunner.Config pendingConfig;
    private EngineRunner.Config pendingProjectionConfig;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        logger = AppLogger.init(this);
        prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        ensureDefaultPrefs();
        setContentView(R.layout.activity_main);
        webView = findViewById(R.id.webView);
        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(true);
        webView.setBackgroundColor(0xFF0B0E14);
        webView.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri uri = request.getUrl();
                if (uri != null && ("http".equalsIgnoreCase(uri.getScheme())
                        || "https".equalsIgnoreCase(uri.getScheme()))) {
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW, uri));
                    } catch (Exception ignored) {
                    }
                    return true;
                }
                return false;
            }
        });
        webView.addJavascriptInterface(new EdgeBridge(), "EdgeBridge");
        webView.loadUrl("file:///android_asset/ui.html");
        Intent bind = new Intent(this, MeshAudioService.class);
        serviceBound = bindService(bind, serviceConnection, Context.BIND_AUTO_CREATE);
        logger.log(AppLogger.INFO, "ui", "android dashboard started");
    }

    private EngineRunner runner() {
        return service == null ? null : service.getRunner();
    }

    private void ensureDefaultPrefs() {
        if (prefs.getString("deviceId", null) == null) {
            prefs.edit()
                    .putString("deviceId", String.valueOf(DeviceIdentity.defaultId(this)))
                    .putString("controlPort", "47100")
                    .putString("audioPort", "47101")
                    .putBoolean("btCapable", false)
                    .putString("btQuality", "100")
                    .putString("btEndpoint", "")
                    .putString("peerSeeds", "")
                    .putString("heartbeatMs", "1000")
                    .putString("peerTimeoutMs", "3000")
                    .putString("marginPct", "15")
                    .putString("dwellMs", "3000")
                    .putString("cooldownMs", "30000")
                    .putBoolean("captureMic", false)
                    .putBoolean("captureAppAudio", false)
                    .putBoolean("playback", true)
                    .putInt("logLevel", AppLogger.DEBUG)
                    .putBoolean("showUnpaired", true)
                    .putBoolean("autoStart", false)
                    .apply();
        }
    }

    private EngineRunner.Config loadConfigFromPrefs() {
        try {
            EngineRunner.Config cfg = new EngineRunner.Config();
            cfg.deviceId = Integer.parseInt(prefs.getString("deviceId",
                    String.valueOf(DeviceIdentity.defaultId(this))));
            cfg.controlPort = Integer.parseInt(prefs.getString("controlPort", "47100"));
            cfg.audioPort = Integer.parseInt(prefs.getString("audioPort", "47101"));
            cfg.btCapable = prefs.getBoolean("btCapable", false);
            cfg.btQuality = Integer.parseInt(prefs.getString("btQuality", "100"));
            String mac = prefs.getString("btEndpoint", "");
            if (mac.equalsIgnoreCase("AA:BB:CC:DD:EE:01")
                    || mac.equalsIgnoreCase("AA:BB:CC:DD:EE:02")) {
                mac = "";
            }
            cfg.btEndpoint = EngineRunner.parseMac(mac);
            cfg.peerSeeds = prefs.getString("peerSeeds", "");
            cfg.heartbeatMs = Integer.parseInt(prefs.getString("heartbeatMs", "1000"));
            cfg.peerTimeoutMs = Integer.parseInt(prefs.getString("peerTimeoutMs", "3000"));
            cfg.switchMarginPct = Integer.parseInt(prefs.getString("marginPct", "15"));
            cfg.dwellMs = Integer.parseInt(prefs.getString("dwellMs", "3000"));
            cfg.cooldownMs = Integer.parseInt(prefs.getString("cooldownMs", "30000"));
            cfg.captureMic = prefs.getBoolean("captureMic", false);
            cfg.captureAppAudio = prefs.getBoolean("captureAppAudio", false);
            if (cfg.captureAppAudio && Build.VERSION.SDK_INT < 29) {
                logger.log(AppLogger.WARN, "ui",
                        "app media capture requires Android 10; disabled");
                cfg.captureAppAudio = false;
            }
            if (cfg.captureAppAudio) cfg.captureMic = false;
            cfg.playback = prefs.getBoolean("playback", true);
            cfg.logLevel = prefs.getInt("logLevel", AppLogger.DEBUG);
            return cfg;
        } catch (Exception e) {
            logger.log(AppLogger.ERROR, "ui", "config load failed: " + e);
            return null;
        }
    }

    private void startFromPrefs() {
        EngineRunner.Config cfg = loadConfigFromPrefs();
        if (cfg == null) {
            toast("Invalid saved configuration");
            return;
        }
        List<String> needed = new ArrayList<>();
        if ((cfg.captureMic || cfg.captureAppAudio)
                && checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.RECORD_AUDIO);
        }
        if (cfg.btCapable && Build.VERSION.SDK_INT >= 31
                && checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.BLUETOOTH_CONNECT);
        }
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.POST_NOTIFICATIONS);
        }
        if (!needed.isEmpty()) {
            pendingConfig = cfg;
            requestPermissions(needed.toArray(new String[0]), REQ_PERMISSIONS);
            return;
        }
        startWithProjectionIfNeeded(cfg);
    }

    private void startWithProjectionIfNeeded(EngineRunner.Config cfg) {
        if (cfg.captureAppAudio && Build.VERSION.SDK_INT >= 29) {
            MediaProjectionManager manager = (MediaProjectionManager)
                    getSystemService(MEDIA_PROJECTION_SERVICE);
            if (manager == null) {
                logger.log(AppLogger.ERROR, "ui",
                        "MediaProjectionManager unavailable");
                toast("Device media capture unavailable");
                return;
            }
            pendingProjectionConfig = cfg;
            logger.log(AppLogger.INFO, "ui",
                    "requesting media projection consent for app audio");
            startActivityForResult(manager.createScreenCaptureIntent(),
                    REQ_MEDIA_PROJECTION);
            return;
        }
        startEngine(cfg);
    }

    private void startEngine(EngineRunner.Config cfg) {
        startEngine(cfg, 0, null);
    }

    private void startEngine(EngineRunner.Config cfg,
                             int projectionResultCode, Intent projectionData) {
        logger.setMinLevel(cfg.logLevel);
        MeshAudioService.start(this, cfg, projectionResultCode, projectionData);
        logger.log(AppLogger.INFO, "ui", "start requested (foreground service)"
                + (cfg.captureAppAudio ? " with app media capture" : ""));
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQ_MEDIA_PROJECTION) return;
        EngineRunner.Config cfg = pendingProjectionConfig;
        pendingProjectionConfig = null;
        if (cfg == null) return;
        if (resultCode == RESULT_OK && data != null) {
            logger.log(AppLogger.INFO, "ui", "media projection consent granted");
            startEngine(cfg, resultCode, data);
        } else {
            logger.log(AppLogger.WARN, "ui",
                    "media projection consent denied result=" + resultCode);
            toast("Device media permission denied");
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions,
                                           int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_PERMISSIONS && pendingConfig != null) {
            EngineRunner.Config cfg = pendingConfig;
            pendingConfig = null;
            for (int i = 0; i < permissions.length; i++) {
                boolean granted = i < grantResults.length
                        && grantResults[i] == PackageManager.PERMISSION_GRANTED;
                logger.log(granted ? AppLogger.INFO : AppLogger.WARN, "ui",
                        "permission " + permissions[i] + " granted=" + granted);
            }
            startWithProjectionIfNeeded(cfg);
        }
    }

    private void stopEngine() {
        if (service != null) service.stopEngineNow();
        else MeshAudioService.requestStop(this);
        toast("Service stopped");
    }

    private void toast(String msg) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }

    private String logsRaw() {
        StringBuilder sb = new StringBuilder();
        String text = logger.recentText(200);
        for (String line : text.split("\n")) {
            if (!line.isEmpty()) sb.append("LOG ").append(line).append('\n');
        }
        return sb.toString();
    }

    private void applyToUi() {
        if (webView == null) return;
        EngineRunner r = runner();
        String status = "";
        String peers = "";
        StringBuilder logText = new StringBuilder(logsRaw());
        if (service != null) {
            if (r != null) {
                status = r.getRawStatus();
                peers = r.getRawPeers();
            } else {
                status = "STATE DOWN\nROLE NONE\nEPOCH 0\nGATEWAY 0\nPEERS 0\n"
                        + "TRUSTED 1\nBT_CAPABLE 0\nBT_CONNECTED 0\nBT_QUALITY 0\n"
                        + "ELIGIBLE 0\nAUDIO_ROUTING 1\nAUDIO_MODE AUTO\n"
                        + "DEVICE_ID " + prefs.getString("deviceId", "0") + "\n"
                        + "HOSTNAME " + DeviceIdentity.hostname(this) + "\n"
                        + "CONTROL_PORT " + prefs.getString("controlPort", "47100") + "\n"
                        + "AUDIO_PORT " + prefs.getString("audioPort", "47101") + "\n"
                        + "LOCAL_IP 0.0.0.0\n";
            }
        }
        String js = "window.edgebtApply(" + JSONObject.quote(status) + ","
                + JSONObject.quote(peers) + "," + JSONObject.quote(logText.toString()) + ");";
        webView.evaluateJavascript(js, null);
    }

    private void commandResult(boolean ok, String response) {
        if (webView == null) return;
        String js = "window.edgebtCommandResult(" + ok + "," + JSONObject.quote(response) + ");";
        webView.evaluateJavascript(js, null);
    }

    private void handleCommand(String raw) {
        String msg = raw == null ? "" : raw.trim();
        if (msg.equals("UP")) {
            startFromPrefs();
            commandResult(true, "OK");
            return;
        }
        if (msg.equals("DOWN")) {
            stopEngine();
            commandResult(true, "OK");
            return;
        }
        if (msg.equals("CLEAR_LOGS")) {
            logger.clear();
            commandResult(true, "OK");
            return;
        }
        if (msg.startsWith("AUDIO_ROUTE ")) {
            EngineRunner r = runner();
            if (r == null) { commandResult(false, "Engine not running"); return; }
            String m = msg.substring(12).trim().toUpperCase(Locale.US);
            int mode = m.equals("MANUAL") ? 1 : (m.equals("OFF") ? 2 : 0);
            r.setAudioRoutingMode(mode);
            commandResult(true, "OK");
            return;
        }
        EngineRunner r = runner();
        if (r == null) {
            commandResult(false, "Engine not running");
            return;
        }
        if (msg.equals("TAKE_LEADER")) {
            r.takeLeader();
        } else if (msg.startsWith("PROMOTE ")) {
            int id = parseInt(msg.substring(8));
            if (id <= 0) { commandResult(false, "Invalid peer ID"); return; }
            r.promotePeer(id);
        } else if (msg.startsWith("ACCEPT ")) {
            int id = parseInt(msg.substring(7));
            if (id <= 0) { commandResult(false, "Invalid peer ID"); return; }
            r.acceptPeer(id);
        } else if (msg.startsWith("REJECT ")) {
            int id = parseInt(msg.substring(7));
            if (id <= 0) { commandResult(false, "Invalid peer ID"); return; }
            r.rejectPeer(id);
        } else if (msg.startsWith("UNPAIR ")) {
            int id = parseInt(msg.substring(7));
            if (id <= 0) { commandResult(false, "Invalid peer ID"); return; }
            r.unpairPeer(id);
        } else if (msg.startsWith("PLAYER ")) {
            String a = msg.substring(7).trim().toLowerCase(Locale.US);
            int cmd = a.equals("play") ? 0 : a.equals("pause") ? 1 : a.equals("next") ? 2
                    : (a.equals("previous") || a.equals("prev")) ? 3
                    : a.equals("stop") ? 4 : 5;
            r.sendPlayerCommand(cmd);
        } else if (msg.equals("DISCOVER") || msg.equals("SEARCH")) {
            r.discover();
        } else {
            commandResult(false, "Unknown command");
            return;
        }
        commandResult(true, "OK");
    }

    private static int parseInt(String s) {
        try {
            return Integer.parseInt(s.trim());
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    public final class EdgeBridge {
        @JavascriptInterface
        public void postMessage(String message) {
            mainHandler.post(() -> {
                if ("refresh".equals(message)) {
                    applyToUi();
                } else {
                    handleCommand(message);
                }
            });
        }
    }

    @Override
    public boolean onCreateOptionsMenu(Menu menu) {
        menu.add(0, 1, 0, "Settings");
        menu.add(0, 2, 1, "Share log");
        menu.add(0, 3, 2, "About");
        return true;
    }

    @Override
    public boolean onOptionsItemSelected(MenuItem item) {
        if (item.getItemId() == 1) {
            showSettingsDialog();
            return true;
        }
        if (item.getItemId() == 2) {
            shareLog();
            return true;
        }
        if (item.getItemId() == 3) {
            if (webView != null) {
                webView.evaluateJavascript(
                        "window.edgebtOpenAbout && window.edgebtOpenAbout()", null);
            }
            return true;
        }
        return super.onOptionsItemSelected(item);
    }

    private void showSettingsDialog() {
        View view = getLayoutInflater().inflate(R.layout.dialog_settings, null);
        CheckBox checkAutoStart = view.findViewById(R.id.checkAutoStart);
        EditText editDeviceId = view.findViewById(R.id.editDeviceId);
        EditText editControlPort = view.findViewById(R.id.editControlPort);
        EditText editAudioPort = view.findViewById(R.id.editAudioPort);
        CheckBox checkBtCapable = view.findViewById(R.id.checkBtCapable);
        EditText editBtQuality = view.findViewById(R.id.editBtQuality);
        EditText editBtEndpoint = view.findViewById(R.id.editBtEndpoint);
        EditText editPeerSeeds = view.findViewById(R.id.editPeerSeeds);
        EditText editHeartbeat = view.findViewById(R.id.editHeartbeat);
        EditText editPeerTimeout = view.findViewById(R.id.editPeerTimeout);
        EditText editMargin = view.findViewById(R.id.editMargin);
        EditText editDwell = view.findViewById(R.id.editDwell);
        EditText editCooldown = view.findViewById(R.id.editCooldown);
        CheckBox checkCaptureMic = view.findViewById(R.id.checkCaptureMic);
        CheckBox checkCaptureAppAudio = view.findViewById(R.id.checkCaptureAppAudio);
        CheckBox checkPlayback = view.findViewById(R.id.checkPlayback);
        Spinner spinnerLogLevel = view.findViewById(R.id.spinnerLogLevel);
        TextView txtAboutTitle = view.findViewById(R.id.txtAboutTitle);
        try {
            String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            txtAboutTitle.setText(getString(R.string.app_name) + " " + version);
        } catch (Exception ignored) {
        }
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this,
                android.R.layout.simple_spinner_item, LOG_LEVELS);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        spinnerLogLevel.setAdapter(adapter);

        checkAutoStart.setChecked(prefs.getBoolean("autoStart", false));
        editDeviceId.setText(prefs.getString("deviceId",
                String.valueOf(DeviceIdentity.defaultId(this))));
        editControlPort.setText(prefs.getString("controlPort", "47100"));
        editAudioPort.setText(prefs.getString("audioPort", "47101"));
        checkBtCapable.setChecked(prefs.getBoolean("btCapable", false));
        editBtQuality.setText(prefs.getString("btQuality", "100"));
        editBtEndpoint.setText(prefs.getString("btEndpoint", ""));
        editPeerSeeds.setText(prefs.getString("peerSeeds", ""));
        editHeartbeat.setText(prefs.getString("heartbeatMs", "1000"));
        editPeerTimeout.setText(prefs.getString("peerTimeoutMs", "3000"));
        editMargin.setText(prefs.getString("marginPct", "15"));
        editDwell.setText(prefs.getString("dwellMs", "3000"));
        editCooldown.setText(prefs.getString("cooldownMs", "30000"));
        checkCaptureMic.setChecked(prefs.getBoolean("captureMic", false));
        boolean appMediaSupported = Build.VERSION.SDK_INT >= 29;
        checkCaptureAppAudio.setEnabled(appMediaSupported);
        if (!appMediaSupported) {
            checkCaptureAppAudio.setText("Route app media (requires Android 10+)");
            checkCaptureAppAudio.setChecked(false);
        } else {
            checkCaptureAppAudio.setChecked(prefs.getBoolean("captureAppAudio", false));
        }
        if (checkCaptureAppAudio.isChecked()) checkCaptureMic.setChecked(false);
        checkCaptureMic.setOnCheckedChangeListener((button, checked) -> {
            if (checked && checkCaptureAppAudio.isChecked()) {
                checkCaptureAppAudio.setChecked(false);
            }
        });
        checkCaptureAppAudio.setOnCheckedChangeListener((button, checked) -> {
            if (checked && checkCaptureMic.isChecked()) {
                checkCaptureMic.setChecked(false);
            }
        });
        checkPlayback.setChecked(prefs.getBoolean("playback", true));
        spinnerLogLevel.setSelection(Math.max(0, Math.min(4,
                prefs.getInt("logLevel", AppLogger.DEBUG))));

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("MeshAudio Settings")
                .setView(view)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Save", null)
                .create();
        dialog.setOnShowListener(d -> dialog.getButton(AlertDialog.BUTTON_POSITIVE)
                .setOnClickListener(v -> {
                    try {
                        int deviceId = parseField(editDeviceId, 0, "device ID");
                        if (deviceId <= 0) throw new IllegalArgumentException("device ID must be > 0");
                        int controlPort = parseField(editControlPort, 47100, "control port");
                        int audioPort = parseField(editAudioPort, 47101, "audio port");
                        if (controlPort <= 0 || controlPort > 65535
                                || audioPort <= 0 || audioPort > 65535) {
                            throw new IllegalArgumentException("ports must be 1..65535");
                        }
                        int btQuality = parseField(editBtQuality, 100, "BT quality");
                        if (btQuality < 0 || btQuality > 100) {
                            throw new IllegalArgumentException("BT quality must be 0..100");
                        }
                        String mac = editBtEndpoint.getText().toString().trim();
                        if (!mac.isEmpty() && mac.split("[:-]").length != 6) {
                            throw new IllegalArgumentException("invalid BT endpoint MAC");
                        }
                        int heartbeat = parseField(editHeartbeat, 1000, "heartbeat ms");
                        int timeout = parseField(editPeerTimeout, 3000, "peer timeout ms");
                        int margin = parseField(editMargin, 15, "margin %");
                        int dwell = parseField(editDwell, 3000, "dwell ms");
                        int cooldown = parseField(editCooldown, 30000, "cooldown ms");
                        prefs.edit()
                                .putString("deviceId", String.valueOf(deviceId))
                                .putString("controlPort", String.valueOf(controlPort))
                                .putString("audioPort", String.valueOf(audioPort))
                                .putBoolean("btCapable", checkBtCapable.isChecked())
                                .putString("btQuality", String.valueOf(btQuality))
                                .putString("btEndpoint", mac)
                                .putString("peerSeeds", editPeerSeeds.getText().toString().trim())
                                .putString("heartbeatMs", String.valueOf(heartbeat))
                                .putString("peerTimeoutMs", String.valueOf(timeout))
                                .putString("marginPct", String.valueOf(margin))
                                .putString("dwellMs", String.valueOf(dwell))
                                .putString("cooldownMs", String.valueOf(cooldown))
                                .putBoolean("captureMic",
                                        checkCaptureMic.isChecked()
                                                && !checkCaptureAppAudio.isChecked())
                                .putBoolean("captureAppAudio",
                                        appMediaSupported
                                                && checkCaptureAppAudio.isChecked())
                                .putBoolean("playback", checkPlayback.isChecked())
                                .putBoolean("autoStart", checkAutoStart.isChecked())
                                .putInt("logLevel", spinnerLogLevel.getSelectedItemPosition())
                                .apply();
                        dialog.dismiss();
                        toast("Settings saved");
                    } catch (Exception e) {
                        toast(e.getMessage());
                    }
                }));
        dialog.show();
    }

    private static int parseField(EditText field, int def, String name) {
        String s = field.getText().toString().trim();
        if (s.isEmpty()) return def;
        try {
            return Integer.parseInt(s);
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException("invalid " + name);
        }
    }

    private void shareLog() {
        String text = logger.recentText(1000)
                + "\nLog file: " + logger.getLogFile().getAbsolutePath() + "\n";
        Intent send = new Intent(Intent.ACTION_SEND);
        send.setType("text/plain");
        send.putExtra(Intent.EXTRA_SUBJECT, "MeshAudio log");
        send.putExtra(Intent.EXTRA_TEXT, text);
        startActivity(Intent.createChooser(send, "Share MeshAudio log"));
    }

    @Override
    protected void onDestroy() {
        if (serviceBound) {
            unbindService(serviceConnection);
            serviceBound = false;
        }
        service = null;
        super.onDestroy();
    }
}
