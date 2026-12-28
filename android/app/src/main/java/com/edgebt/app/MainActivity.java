package com.edgebt.app;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.TextView;
import android.widget.Toast;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

public final class MainActivity extends Activity {
    private static final int REQ_PERMISSIONS = 100;
    private static final String PREFS = "edge_bt";
    private static final String[] LOG_LEVELS = {"ERROR", "WARN", "INFO", "DEBUG", "TRACE"};

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private AppLogger logger;
    private AppLogger.Listener logListener;
    private EngineRunner runner;
    private EngineRunner.Config pendingConfig;
    private List<EngineRunner.PeerInfo> lastPeers = new ArrayList<>();
    private boolean showUnpaired = false;

    private TextView txtOwnInfo;
    private TextView txtStatus;
    private TextView txtLog;
    private ScrollView scrollLog;
    private ScrollView configPanel;
    private LinearLayout layoutPeers;
    private Button btnStartStop;
    private Button btnAudioRouting;
    private CheckBox checkShowUnpaired;

    private EditText editDeviceId;
    private EditText editControlPort;
    private EditText editAudioPort;
    private CheckBox checkBtCapable;
    private EditText editBtQuality;
    private EditText editBtEndpoint;
    private EditText editPeerSeeds;
    private EditText editPeerId;
    private EditText editHeartbeat;
    private EditText editPeerTimeout;
    private EditText editMargin;
    private EditText editDwell;
    private EditText editCooldown;
    private CheckBox checkCaptureMic;
    private CheckBox checkPlayback;
    private Spinner spinnerLogLevel;
    private SharedPreferences prefs;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        logger = AppLogger.init(this);
        prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        setContentView(R.layout.activity_main);
        bindViews();
        setupUi();
        loadPrefs();
        logger.log(AppLogger.INFO, "ui", "app started log_file=" + logger.getLogFile().getAbsolutePath());
    }

    private void bindViews() {
        txtOwnInfo = findViewById(R.id.txtOwnInfo);
        txtStatus = findViewById(R.id.txtStatus);
        txtLog = findViewById(R.id.txtLog);
        scrollLog = findViewById(R.id.scrollLog);
        configPanel = findViewById(R.id.configPanel);
        layoutPeers = findViewById(R.id.layoutPeers);
        btnStartStop = findViewById(R.id.btnStartStop);
        btnAudioRouting = findViewById(R.id.btnAudioRouting);
        checkShowUnpaired = findViewById(R.id.checkShowUnpaired);

        editDeviceId = findViewById(R.id.editDeviceId);
        editControlPort = findViewById(R.id.editControlPort);
        editAudioPort = findViewById(R.id.editAudioPort);
        checkBtCapable = findViewById(R.id.checkBtCapable);
        editBtQuality = findViewById(R.id.editBtQuality);
        editBtEndpoint = findViewById(R.id.editBtEndpoint);
        editPeerSeeds = findViewById(R.id.editPeerSeeds);
        editPeerId = findViewById(R.id.editPeerId);
        editHeartbeat = findViewById(R.id.editHeartbeat);
        editPeerTimeout = findViewById(R.id.editPeerTimeout);
        editMargin = findViewById(R.id.editMargin);
        editDwell = findViewById(R.id.editDwell);
        editCooldown = findViewById(R.id.editCooldown);
        checkCaptureMic = findViewById(R.id.checkCaptureMic);
        checkPlayback = findViewById(R.id.checkPlayback);
        spinnerLogLevel = findViewById(R.id.spinnerLogLevel);
    }

    private void setupUi() {
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this,
                android.R.layout.simple_spinner_item, LOG_LEVELS);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        spinnerLogLevel.setAdapter(adapter);

        Button btnSearch = findViewById(R.id.btnSearch);
        Button btnTakeGateway = findViewById(R.id.btnTakeGateway);
        Button btnShare = findViewById(R.id.btnShareLog);
        Button btnClear = findViewById(R.id.btnClearLog);
        Button btnSettings = findViewById(R.id.btnSettings);
        Button btnAcceptPeer = findViewById(R.id.btnAcceptPeer);
        Button btnRejectPeer = findViewById(R.id.btnRejectPeer);
        Button btnUnpairPeer = findViewById(R.id.btnUnpairPeer);

        btnStartStop.setOnClickListener(v -> {
            if (runner != null && runner.isRunning()) {
                stopEngine();
            } else {
                onStartClicked();
            }
        });
        btnSearch.setOnClickListener(v -> {
            if (runner != null) {
                runner.discover();
                logger.log(AppLogger.INFO, "ui", "discovery requested");
            } else {
                logger.log(AppLogger.WARN, "ui", "start engine before discovery");
            }
        });
        btnTakeGateway.setOnClickListener(v -> {
            if (runner != null) {
                runner.takeLeader();
                logger.log(AppLogger.INFO, "ui", "take gateway requested");
            } else {
                logger.log(AppLogger.WARN, "ui", "start engine before taking gateway");
            }
        });
        btnAudioRouting.setOnClickListener(v -> {
            if (runner != null && runner.isRunning()) {
                runner.toggleAudioRouting();
                logger.log(AppLogger.INFO, "ui", "audio routing toggle requested");
            } else {
                logger.log(AppLogger.WARN, "ui", "start engine before toggling audio routing");
            }
        });
        btnShare.setOnClickListener(v -> shareLog());
        btnClear.setOnClickListener(v -> {
            logger.clear();
            txtLog.setText("");
        });
        btnSettings.setOnClickListener(v -> configPanel.setVisibility(
                configPanel.getVisibility() == View.VISIBLE ? View.GONE : View.VISIBLE));
        btnAcceptPeer.setOnClickListener(v -> sendPeerAction(true, peerIdFromField(), false));
        btnRejectPeer.setOnClickListener(v -> sendPeerAction(false, peerIdFromField(), false));
        btnUnpairPeer.setOnClickListener(v -> sendPeerAction(false, peerIdFromField(), true));
        checkShowUnpaired.setOnCheckedChangeListener((button, checked) -> {
            showUnpaired = checked;
            prefs.edit().putBoolean("showUnpaired", checked).apply();
            renderPeers();
        });

        logListener = line -> mainHandler.post(() -> {
            String text = txtLog.getText().toString() + line + "\n";
            if (text.length() > 80000) {
                text = text.substring(text.length() - 80000);
            }
            txtLog.setText(text);
            scrollLog.post(() -> scrollLog.fullScroll(View.FOCUS_DOWN));
        });
        logger.addListener(logListener);
        txtLog.setText(logger.recentText(400));
    }

    private void loadPrefs() {
        String storedId = prefs.getString("deviceId", null);
        if (storedId == null || storedId.isEmpty() || storedId.equals("2")) {
            storedId = String.valueOf(DeviceIdentity.defaultId(this));
            prefs.edit().putString("deviceId", storedId).apply();
        }
        editDeviceId.setText(storedId);
        editControlPort.setText(prefs.getString("controlPort", "47100"));
        editAudioPort.setText(prefs.getString("audioPort", "47101"));
        checkBtCapable.setChecked(prefs.getBoolean("btCapable", false));
        editBtQuality.setText(prefs.getString("btQuality", "100"));
        editBtEndpoint.setText(prefs.getString("btEndpoint", "AA:BB:CC:DD:EE:02"));
        editPeerSeeds.setText(prefs.getString("peerSeeds", ""));
        editHeartbeat.setText(prefs.getString("heartbeatMs", "1000"));
        editPeerTimeout.setText(prefs.getString("peerTimeoutMs", "3000"));
        editMargin.setText(prefs.getString("marginPct", "15"));
        editDwell.setText(prefs.getString("dwellMs", "3000"));
        editCooldown.setText(prefs.getString("cooldownMs", "30000"));
        checkCaptureMic.setChecked(prefs.getBoolean("captureMic", false));
        checkPlayback.setChecked(prefs.getBoolean("playback", true));
        showUnpaired = prefs.getBoolean("showUnpaired", false);
        checkShowUnpaired.setChecked(showUnpaired);
        int level = prefs.getInt("logLevel", AppLogger.DEBUG);
        spinnerLogLevel.setSelection(Math.max(0, Math.min(4, level)));
        logger.setMinLevel(level);
        txtOwnInfo.setText("Own info: not started\nLog file: "
                + logger.getLogFile().getAbsolutePath());
        txtStatus.setText("Stopped");
        renderPeers();
    }

    private void savePrefs(EngineRunner.Config cfg) {
        prefs.edit()
                .putString("deviceId", String.valueOf(cfg.deviceId))
                .putString("controlPort", String.valueOf(cfg.controlPort))
                .putString("audioPort", String.valueOf(cfg.audioPort))
                .putBoolean("btCapable", cfg.btCapable)
                .putString("btQuality", String.valueOf(cfg.btQuality))
                .putString("btEndpoint", formatMac(cfg.btEndpoint))
                .putString("peerSeeds", editPeerSeeds.getText().toString())
                .putString("heartbeatMs", String.valueOf(cfg.heartbeatMs))
                .putString("peerTimeoutMs", String.valueOf(cfg.peerTimeoutMs))
                .putString("marginPct", String.valueOf(cfg.switchMarginPct))
                .putString("dwellMs", String.valueOf(cfg.dwellMs))
                .putString("cooldownMs", String.valueOf(cfg.cooldownMs))
                .putBoolean("captureMic", cfg.captureMic)
                .putBoolean("playback", cfg.playback)
                .putInt("logLevel", cfg.logLevel)
                .putBoolean("showUnpaired", showUnpaired)
                .apply();
    }

    private int intField(EditText field, int def, String name) {
        String s = field.getText().toString().trim();
        if (s.isEmpty()) return def;
        try {
            return Integer.parseInt(s);
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException("invalid " + name + ": " + s);
        }
    }

    private EngineRunner.Config buildConfig() {
        try {
            EngineRunner.Config cfg = new EngineRunner.Config();
            cfg.deviceId = intField(editDeviceId, 0, "device ID");
            if (cfg.deviceId <= 0) throw new IllegalArgumentException("device ID must be > 0");
            cfg.controlPort = intField(editControlPort, 47100, "control port");
            cfg.audioPort = intField(editAudioPort, 47101, "audio port");
            if (cfg.controlPort <= 0 || cfg.controlPort > 65535
                    || cfg.audioPort <= 0 || cfg.audioPort > 65535) {
                throw new IllegalArgumentException("ports must be 1..65535");
            }
            cfg.btCapable = checkBtCapable.isChecked();
            cfg.btQuality = intField(editBtQuality, 100, "BT quality");
            if (cfg.btQuality < 0 || cfg.btQuality > 100) {
                throw new IllegalArgumentException("BT quality must be 0..100");
            }
            String mac = editBtEndpoint.getText().toString().trim();
            if (!mac.isEmpty() && mac.split("[:-]").length != 6) {
                throw new IllegalArgumentException("invalid BT endpoint MAC: " + mac);
            }
            cfg.btEndpoint = EngineRunner.parseMac(mac);
            cfg.peerSeeds = editPeerSeeds.getText().toString().trim();
            cfg.heartbeatMs = intField(editHeartbeat, 1000, "heartbeat ms");
            cfg.peerTimeoutMs = intField(editPeerTimeout, 3000, "peer timeout ms");
            cfg.switchMarginPct = intField(editMargin, 15, "margin %");
            cfg.dwellMs = intField(editDwell, 3000, "dwell ms");
            cfg.cooldownMs = intField(editCooldown, 30000, "cooldown ms");
            if (cfg.heartbeatMs <= 0 || cfg.peerTimeoutMs <= 0 || cfg.dwellMs <= 0
                    || cfg.cooldownMs <= 0 || cfg.switchMarginPct <= 0) {
                throw new IllegalArgumentException("timers and margin must be > 0");
            }
            cfg.captureMic = checkCaptureMic.isChecked();
            cfg.playback = checkPlayback.isChecked();
            cfg.logLevel = spinnerLogLevel.getSelectedItemPosition();
            return cfg;
        } catch (Exception e) {
            logger.log(AppLogger.ERROR, "ui", "config error: " + e.getMessage());
            Toast.makeText(this, e.getMessage(), Toast.LENGTH_LONG).show();
            return null;
        }
    }

    private void onStartClicked() {
        EngineRunner.Config cfg = buildConfig();
        if (cfg == null) return;
        List<String> needed = new ArrayList<>();
        if (cfg.captureMic
                && checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.RECORD_AUDIO);
        }
        if (cfg.btCapable && Build.VERSION.SDK_INT >= 31
                && checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.BLUETOOTH_CONNECT);
        }
        if (!needed.isEmpty()) {
            pendingConfig = cfg;
            requestPermissions(needed.toArray(new String[0]), REQ_PERMISSIONS);
            return;
        }
        startWithConfig(cfg);
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions,
                                           int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_PERMISSIONS) {
            for (int i = 0; i < permissions.length; i++) {
                boolean granted = i < grantResults.length
                        && grantResults[i] == PackageManager.PERMISSION_GRANTED;
                logger.log(granted ? AppLogger.INFO : AppLogger.WARN, "ui",
                        "permission " + permissions[i] + " granted=" + granted);
            }
            if (pendingConfig != null) {
                EngineRunner.Config cfg = pendingConfig;
                pendingConfig = null;
                startWithConfig(cfg);
            }
        }
    }

    private void startWithConfig(EngineRunner.Config cfg) {
        stopEngine();
        logger.setMinLevel(cfg.logLevel);
        savePrefs(cfg);
        runner = new EngineRunner(this, cfg, (ownInfo, status, peers) ->
                mainHandler.post(() -> {
                    txtOwnInfo.setText(ownInfo);
                    txtStatus.setText(status);
                    lastPeers = peers;
                    renderPeers();
                    btnStartStop.setText(runner != null && runner.isRunning() ? "Stop" : "Start");
                    btnAudioRouting.setText("Audio routing: "
                            + EngineRunner.routingModeName(
                                runner != null ? runner.audioRoutingMode() : 0));
                }));
        runner.start();
        btnStartStop.setText("Stop");
        logger.log(AppLogger.INFO, "ui", "start requested");
    }

    private void stopEngine() {
        if (runner != null) {
            runner.stop();
            runner = null;
            btnStartStop.setText("Start");
            txtStatus.setText("Stopped");
            logger.log(AppLogger.INFO, "ui", "stop requested");
        }
    }

    private int peerIdFromField() {
        String text = editPeerId.getText().toString().trim();
        try {
            return Integer.parseInt(text);
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    private void sendPeerAction(boolean pair, int id, boolean unpair) {
        if (runner == null) {
            logger.log(AppLogger.WARN, "ui", "start engine before pairing peers");
            Toast.makeText(this, "Start engine first", Toast.LENGTH_SHORT).show();
            return;
        }
        if (id <= 0) {
            logger.log(AppLogger.WARN, "ui", "enter peer ID");
            Toast.makeText(this, "Enter peer ID", Toast.LENGTH_SHORT).show();
            return;
        }
        if (unpair) {
            runner.unpairPeer(id);
            logger.log(AppLogger.INFO, "ui", "unpair requested id=" + id);
        } else if (pair) {
            runner.acceptPeer(id);
            logger.log(AppLogger.INFO, "ui", "pair up requested id=" + id);
        } else {
            runner.rejectPeer(id);
            logger.log(AppLogger.INFO, "ui", "reject requested id=" + id);
        }
    }

    private static String formatLatency(long latencyUs) {
        if (latencyUs == 0xFFFFFFFFL) return "-";
        return String.format(Locale.US, "%.1f ms", latencyUs / 1000.0);
    }

    private void renderPeers() {
        if (layoutPeers == null) return;
        layoutPeers.removeAllViews();
        int hidden = 0;
        int shown = 0;
        for (EngineRunner.PeerInfo p : lastPeers) {
            if (!p.trusted && !p.joinRequested && !p.pairingOut && !showUnpaired) {
                hidden++;
                continue;
            }
            boolean gateway = p.role == 2;
            String label = (p.name != null && !p.name.isEmpty()) ? p.name : ("Peer #" + p.id);
            String line = (gateway ? "★ " : (p.trusted ? "  " : "? "))
                    + label + " (#" + p.id + ")  "
                    + p.ip + ":" + p.controlPort + "/" + p.audioPort
                    + "  " + formatLatency(p.latencyUs)
                    + (p.trusted ? "  paired" : "  UNPAIRED")
                    + (p.joinRequested ? "  PAIR REQUEST" : "")
                    + (p.pairingOut ? "  PAIRING..." : "")
                    + (gateway ? "  LEADER/GATEWAY" : "")
                    + (p.btCapable ? "  BT " + p.quality + "%" : "");
            TextView row = new TextView(this);
            row.setText(line);
            row.setPadding(8, 12, 8, 12);
            row.setTextSize(12f);
            row.setBackgroundResource(android.R.drawable.list_selector_background);
            row.setOnClickListener(v -> showPeerDialog(p));
            layoutPeers.addView(row);
            shown++;
        }
        if (hidden > 0) {
            TextView note = new TextView(this);
            note.setText("Hidden unpaired peers: " + hidden + " (enable Show unpaired)");
            note.setPadding(8, 8, 8, 8);
            note.setTextSize(11f);
            layoutPeers.addView(note);
        }
        if (shown == 0 && hidden == 0) {
            TextView note = new TextView(this);
            note.setText("No peers discovered. Press Discovery.");
            note.setPadding(8, 8, 8, 8);
            note.setTextSize(11f);
            layoutPeers.addView(note);
        }
    }

    private void showPeerDialog(EngineRunner.PeerInfo p) {
        String title = (p.name != null && !p.name.isEmpty()) ? p.name : ("Peer #" + p.id);
        String msg = "Name: " + title + "\n"
                + "Peer ID: " + p.id + "\n"
                + "IP: " + p.ip + "\n"
                + "Control port: " + p.controlPort + "\n"
                + "Audio port: " + p.audioPort + "\n"
                + "Median latency: " + formatLatency(p.latencyUs) + "\n"
                + "State: " + EngineRunner.stateName(p.state) + "\n"
                + "Role: " + EngineRunner.roleName(p.role)
                + (p.role == 2 ? " ★ (leader/gateway)" : "") + "\n"
                + "BT capable: " + p.btCapable + "  quality: " + p.quality + "%\n"
                + "Paired: " + (p.trusted ? "yes" : "no") + "\n"
                + "Pair request pending: " + (p.joinRequested ? "yes (accept needed)" : "no") + "\n"
                + "Pairing in progress: " + (p.pairingOut ? "yes (waiting peer)" : "no");
        AlertDialog.Builder builder = new AlertDialog.Builder(this)
                .setTitle(title)
                .setMessage(msg)
                .setNegativeButton("Close", null);
        if (p.trusted) {
            builder.setPositiveButton("Unpair", (d, w) -> sendPeerAction(false, p.id, true));
        } else if (p.pairingOut) {
            builder.setPositiveButton("Cancel pairing", (d, w) -> sendPeerAction(false, p.id, false));
        } else {
            String label = p.joinRequested ? "Accept pairing" : "Pair up";
            builder.setPositiveButton(label, (d, w) -> sendPeerAction(true, p.id, false));
        }
        builder.show();
    }

    private void shareLog() {
        String text = logger.recentText(1000)
                + "\nLog file: " + logger.getLogFile().getAbsolutePath() + "\n";
        Intent send = new Intent(Intent.ACTION_SEND);
        send.setType("text/plain");
        send.putExtra(Intent.EXTRA_SUBJECT, "EdgeBT log");
        send.putExtra(Intent.EXTRA_TEXT, text);
        startActivity(Intent.createChooser(send, "Share EdgeBT log"));
    }

    private static String formatMac(byte[] ep) {
        return String.format(Locale.US, "%02X:%02X:%02X:%02X:%02X:%02X",
                ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]);
    }

    @Override
    protected void onDestroy() {
        stopEngine();
        if (logListener != null) {
            logger.removeListener(logListener);
        }
        super.onDestroy();
    }
}
