package io.github.mrfastwind.meshaudio;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Binder;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import java.util.ArrayList;
import java.util.List;

public final class MeshAudioService extends Service {
    public interface StatusListener {
        void onStatus(String ownInfo, String status, List<EngineRunner.PeerInfo> peers);
    }

    public final class LocalBinder extends Binder {
        public MeshAudioService getService() {
            return MeshAudioService.this;
        }
    }

    public static final String ACTION_START = "io.github.mrfastwind.meshaudio.action.START";
    public static final String ACTION_STOP = "io.github.mrfastwind.meshaudio.action.STOP";
    public static final String ACTION_PLAYER_TOGGLE = "io.github.mrfastwind.meshaudio.action.PLAYER_TOGGLE";
    public static final String ACTION_PLAYER_NEXT = "io.github.mrfastwind.meshaudio.action.PLAYER_NEXT";
    public static final String ACTION_PLAYER_PREVIOUS = "io.github.mrfastwind.meshaudio.action.PLAYER_PREVIOUS";
    public static final String ACTION_PROMOTE = "io.github.mrfastwind.meshaudio.action.PROMOTE";
    public static final String EXTRA_CONFIG = "engine_config";
    public static final String EXTRA_PROJECTION_RESULT_CODE = "projection_result_code";
    public static final String EXTRA_PROJECTION_DATA = "projection_data";

    private static final String CHANNEL_ID = "mesh_audio_engine";
    private static final int NOTIFICATION_ID = 47101;
    private static final String PREFS = "mesh_audio";

    private final LocalBinder binder = new LocalBinder();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private EngineRunner runner;
    private StatusListener statusListener;
    private String lastOwnInfo = "";
    private String lastStatus = "Stopped";
    private List<EngineRunner.PeerInfo> lastPeers = new ArrayList<>();
    private String lastNotificationTitle = "";
    private String lastNotificationText = "";
    private boolean lastNotificationPlaying = false;
    private volatile boolean mediaPlaying = false;
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    private AppLogger logger;

    public static void start(Context context, EngineRunner.Config cfg) {
        start(context, cfg, 0, null);
    }

    public static void start(Context context, EngineRunner.Config cfg,
                             int projectionResultCode, Intent projectionData) {
        Intent intent = new Intent(context, MeshAudioService.class)
                .setAction(ACTION_START)
                .putExtra(EXTRA_CONFIG, cfg);
        if (projectionData != null) {
            intent.putExtra(EXTRA_PROJECTION_RESULT_CODE, projectionResultCode);
            intent.putExtra(EXTRA_PROJECTION_DATA, projectionData);
        }
        if (Build.VERSION.SDK_INT >= 26) {
            context.startForegroundService(intent);
        } else {
            context.startService(intent);
        }
    }

    public static void requestStop(Context context) {
        context.startService(new Intent(context, MeshAudioService.class)
                .setAction(ACTION_STOP));
    }

    @Override
    public void onCreate() {
        super.onCreate();
        logger = AppLogger.init(this);
        createNotificationChannel();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return binder;
    }

    public EngineRunner getRunner() {
        return runner;
    }

    public boolean isRunning() {
        return runner != null && runner.isRunning();
    }

    public void setStatusListener(StatusListener listener) {
        statusListener = listener;
        if (listener != null) {
            listener.onStatus(lastOwnInfo, lastStatus, lastPeers);
        }
    }

    public void stopEngineNow() {
        stopEngineInternal(true);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent != null ? intent.getAction() : null;
        if (ACTION_STOP.equals(action)) {
            stopEngineInternal(true);
            return START_NOT_STICKY;
        }
        if (ACTION_PLAYER_TOGGLE.equals(action)) {
            togglePlayer();
            return START_STICKY;
        }
        if (ACTION_PLAYER_NEXT.equals(action)) {
            sendPlayer(2);
            return START_STICKY;
        }
        if (ACTION_PLAYER_PREVIOUS.equals(action)) {
            sendPlayer(3);
            return START_STICKY;
        }
        if (ACTION_PROMOTE.equals(action)) {
            if (runner != null) {
                runner.takeLeader();
                logger.log(AppLogger.INFO, "service", "promote requested from notification");
            }
            return START_STICKY;
        }
        EngineRunner.Config cfg = null;
        if (intent != null) {
            Object extra = intent.getSerializableExtra(EXTRA_CONFIG);
            if (extra instanceof EngineRunner.Config) {
                cfg = (EngineRunner.Config) extra;
            }
        }
        if (cfg == null) {
            cfg = loadConfigFromPrefs();
            if (cfg != null && cfg.captureAppAudio) {
                cfg.captureAppAudio = false;
                logger.log(AppLogger.WARN, "service",
                        "app media capture requires fresh user consent; start from app");
            }
        }
        int projectionResultCode = 0;
        Intent projectionData = null;
        if (intent != null) {
            projectionResultCode = intent.getIntExtra(
                    EXTRA_PROJECTION_RESULT_CODE, 0);
            if (Build.VERSION.SDK_INT >= 33) {
                projectionData = intent.getParcelableExtra(
                        EXTRA_PROJECTION_DATA, Intent.class);
            } else {
                projectionData = intent.getParcelableExtra(EXTRA_PROJECTION_DATA);
            }
        }
        if (cfg != null && cfg.captureAppAudio && projectionData == null) {
            logger.log(AppLogger.WARN, "service",
                    "app media capture requested without projection consent; disabling");
            cfg.captureAppAudio = false;
        }
        if (cfg != null) {
            startEngine(cfg, projectionResultCode, projectionData);
        } else if (runner == null) {
            stopEngineInternal(true);
            return START_NOT_STICKY;
        }
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        if (runner != null) {
            runner.stop();
            runner = null;
            releaseRuntimeLocks();
        }
        super.onDestroy();
    }

    private void startEngine(EngineRunner.Config cfg) {
        startEngine(cfg, 0, null);
    }

    private void startEngine(EngineRunner.Config cfg,
                             int projectionResultCode, Intent projectionData) {
        if (runner != null) {
            runner.stop();
            runner = null;
        }
        logger.setMinLevel(cfg.logLevel);
        int types = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
        if (cfg.captureMic && Build.VERSION.SDK_INT >= 30) {
            types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
        }
        if (cfg.captureAppAudio && projectionData != null
                && Build.VERSION.SDK_INT >= 29) {
            types |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION;
        }
        startForegroundCompat(types, buildNotification("Starting", "MeshAudio starting"));
        acquireRuntimeLocks();
        lastStatus = "Starting";
        lastOwnInfo = "";
        lastPeers = new ArrayList<>();
        runner = new EngineRunner(this, cfg, (ownInfo, status, peers) -> {
            lastOwnInfo = ownInfo;
            lastStatus = status;
            lastPeers = peers;
            mainHandler.post(() -> {
                if (statusListener != null) {
                    statusListener.onStatus(ownInfo, status, peers);
                }
                updateNotification(status);
            });
        }, projectionResultCode, projectionData);
        runner.start();
        logger.log(AppLogger.INFO, "service", "engine started in foreground service"
                + (cfg.captureAppAudio ? " with app media capture" : ""));
    }

    private void stopEngineInternal(boolean stopSelf) {
        if (runner != null) {
            runner.stop();
            runner = null;
        }
        releaseRuntimeLocks();
        lastStatus = "Stopped";
        lastOwnInfo = "";
        lastPeers = new ArrayList<>();
        if (statusListener != null) {
            mainHandler.post(() -> {
                if (statusListener != null) {
                    statusListener.onStatus("", "Stopped", new ArrayList<>());
                }
            });
        }
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm != null) {
            nm.cancel(NOTIFICATION_ID);
        }
        lastNotificationTitle = "";
        lastNotificationText = "";
        stopForeground(STOP_FOREGROUND_REMOVE);
        if (stopSelf) {
            stopSelf();
        }
    }

    private void togglePlayer() {
        int command = mediaPlaying ? 1 : 0;
        if (runner != null) {
            runner.sendPlayerCommand(command);
        }
        mediaPlaying = !mediaPlaying;
        logger.log(AppLogger.INFO, "service", "notification player "
                + (mediaPlaying ? "resume" : "pause"));
        updateNotification(lastStatus);
    }

    private void sendPlayer(int command) {
        if (runner != null) {
            runner.sendPlayerCommand(command);
            logger.log(AppLogger.INFO, "service", "notification player command=" + command);
        }
    }

    private void acquireRuntimeLocks() {
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            if (pm != null && wakeLock == null) {
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "MeshAudio:engine");
                wakeLock.setReferenceCounted(false);
                wakeLock.acquire();
            }
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "service", "wake lock failed: " + t);
        }
        try {
            WifiManager wm = (WifiManager) getApplicationContext()
                    .getSystemService(Context.WIFI_SERVICE);
            if (wm != null && wifiLock == null) {
                int mode = Build.VERSION.SDK_INT >= 29
                        ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                        : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
                wifiLock = wm.createWifiLock(mode, "MeshAudio:stream");
                wifiLock.setReferenceCounted(false);
                wifiLock.acquire();
            }
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "service", "wifi lock failed: " + t);
        }
    }

    private void releaseRuntimeLocks() {
        if (wakeLock != null) {
            try {
                if (wakeLock.isHeld()) wakeLock.release();
            } catch (Throwable ignored) {
            }
            wakeLock = null;
        }
        if (wifiLock != null) {
            try {
                if (wifiLock.isHeld()) wifiLock.release();
            } catch (Throwable ignored) {
            }
            wifiLock = null;
        }
    }

    private void startForegroundCompat(int types, Notification notification) {
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, notification, types);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm == null) return;
        NotificationChannel channel = new NotificationChannel(
                CHANNEL_ID, "MeshAudio audio routing", NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("Keeps MeshAudio audio routing active in background");
        channel.setShowBadge(false);
        channel.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
        nm.createNotificationChannel(channel);
    }

    private String lineValue(String text, String prefix) {
        if (text == null) return "";
        for (String line : text.split("\n")) {
            if (line.startsWith(prefix)) return line.substring(prefix.length()).trim();
        }
        return "";
    }

    private String compactStatus(String status) {
        if (status == null || status.equals("Stopped")) return "Stopped";
        String state = lineValue(status, "State:");
        String role = lineValue(status, "Role:");
        String mode = lineValue(status, "Audio routing:");
        String peers = lineValue(status, "Peers:");
        StringBuilder sb = new StringBuilder();
        if (!state.isEmpty()) sb.append(state);
        if (!role.isEmpty()) sb.append(" · ").append(role);
        if (!mode.isEmpty()) sb.append(" · ").append(mode);
        if (!peers.isEmpty()) sb.append(" · ").append(peers);
        return sb.length() == 0 ? "Routing" : sb.toString();
    }

    private Notification buildNotification(String title, String text) {
        Intent open = new Intent(this, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent contentIntent = PendingIntent.getActivity(
                this, 0, open,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder builder = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        builder.setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(title)
                .setContentText(text)
                .setContentIntent(contentIntent)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(Notification.CATEGORY_TRANSPORT)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(new Notification.Action.Builder(
                        mediaPlaying ? android.R.drawable.ic_media_pause
                                : android.R.drawable.ic_media_play,
                        mediaPlaying ? "Pause" : "Resume",
                        servicePending(ACTION_PLAYER_TOGGLE, 1)).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_media_next, "Next",
                        servicePending(ACTION_PLAYER_NEXT, 3)).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_media_previous, "Prev",
                        servicePending(ACTION_PLAYER_PREVIOUS, 4)).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_menu_upload, "Promote",
                        servicePending(ACTION_PROMOTE, 5)).build());
        if (Build.VERSION.SDK_INT >= 21) {
            builder.setStyle(new Notification.MediaStyle()
                    .setShowActionsInCompactView(0, 1, 2));
        }
        return builder.build();
    }

    private PendingIntent servicePending(String action, int requestCode) {
        Intent intent = new Intent(this, MeshAudioService.class).setAction(action);
        return PendingIntent.getService(
                this, requestCode, intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    private void updateNotification(String status) {
        String compact = compactStatus(status);
        String title = "MeshAudio · " + compact;
        String text = status != null && status.contains("Role: GATEWAY")
                ? "Gateway active · media routing ready"
                : "MeshAudio engine running in background";
        if (title.equals(lastNotificationTitle) && text.equals(lastNotificationText)
                && mediaPlaying == lastNotificationPlaying) {
            return;
        }
        lastNotificationTitle = title;
        lastNotificationText = text;
        lastNotificationPlaying = mediaPlaying;
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm != null) {
            nm.notify(NOTIFICATION_ID, buildNotification(title, text));
        }
    }

    private EngineRunner.Config loadConfigFromPrefs() {
        SharedPreferences prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        try {
            EngineRunner.Config cfg = new EngineRunner.Config();
            cfg.deviceId = Integer.parseInt(prefs.getString("deviceId", "0"));
            if (cfg.deviceId <= 0) return null;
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
            cfg.playback = prefs.getBoolean("playback", true);
            cfg.logLevel = prefs.getInt("logLevel", AppLogger.DEBUG);
            return cfg;
        } catch (Exception e) {
            logger.log(AppLogger.ERROR, "service", "load config failed: " + e);
            return null;
        }
    }
}
