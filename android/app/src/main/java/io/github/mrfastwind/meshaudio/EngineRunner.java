package io.github.mrfastwind.meshaudio;

import android.Manifest;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothProfile;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.media.AudioManager;
import android.view.KeyEvent;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioPlaybackCaptureConfiguration;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.lang.reflect.Method;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.Inet4Address;
import java.net.InetSocketAddress;
import java.net.NetworkInterface;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.TimeUnit;

public final class EngineRunner implements Runnable {
    public interface StatusListener {
        void onStatus(String ownInfo, String status, List<PeerInfo> peers);
    }

    public static final class PeerInfo {
        public int id;
        public String name;
        public boolean trusted;
        public boolean joinRequested;
        public boolean pairingOut;
        public boolean btCapable;
        public int quality;
        public int role;
        public int state;
        public int controlPort;
        public int audioPort;
        public String ip;
        public long latencyUs;
    }

    public static final class Config implements java.io.Serializable {
        private static final long serialVersionUID = 1L;
        public int deviceId = 2;
        public int controlPort = 47100;
        public int audioPort = 47101;
        public boolean btCapable = false;
        public byte[] btEndpoint = new byte[6];
        public int btQuality = 100;
        public int heartbeatMs = 1000;
        public int peerTimeoutMs = 3000;
        public int switchMarginPct = 15;
        public int dwellMs = 3000;
        public int cooldownMs = 30000;
        public String peerSeeds = "";
        public boolean captureMic = false;
        public boolean captureAppAudio = false;
        public boolean playback = true;
        public int logLevel = AppLogger.DEBUG;
    }

    private static final int SAMPLE_RATE = 48000;
    private static final int CAPTURE_CHANNELS = 1;
    private static final int APP_CAPTURE_CHANNELS = 2;

    private final Context context;
    private final Config config;
    private final StatusListener statusListener;
    private final int projectionResultCode;
    private final Intent projectionData;
    private final AppLogger logger;
    private final List<InetSocketAddress> seeds = new ArrayList<>();
    private final ConcurrentLinkedQueue<PcmChunk> captureQueue = new ConcurrentLinkedQueue<>();
    private final ConcurrentLinkedQueue<int[]> commands = new ConcurrentLinkedQueue<>();
    private final Set<Integer> pairedDevices = new HashSet<>();
    private final SharedPreferences prefs;

    private volatile boolean running = false;
    private volatile boolean statusDirty = true;
    private Thread engineThread;
    private long nativeHandle = 0;
    private DatagramSocket controlSocket;
    private ServerSocket audioServer;
    private volatile Socket audioSenderSocket;
    private Thread audioSenderThread;
    private volatile boolean audioThreadsRunning = false;
    private final ArrayBlockingQueue<OutgoingAudio> audioOutgoing = new ArrayBlockingQueue<>(128);
    private final ConcurrentLinkedQueue<IncomingAudio> audioIncoming = new ConcurrentLinkedQueue<>();
    private final ArrayBlockingQueue<PlaybackChunk> playbackQueue = new ArrayBlockingQueue<>(8);
    private final Object playbackLock = new Object();
    private Thread playbackThread;
    private volatile boolean playbackRunning = false;
    private volatile int pipelineState = 0;
    private volatile int pipelineRole = 0;
    private volatile int pipelineEpoch = 0;
    private volatile int pipelineGatewayId = 0;
    private volatile int routingMode = 0;
    private volatile String rawStatus = "";
    private volatile String rawPeers = "";
    private long startNs;
    private long lastStatusNs;
    private long lastStatsNs;
    private AudioTrack audioTrack;
    private int trackChannels;
    private int trackRate;
    private volatile boolean audioErrorLogged;
    private long playbackWrites = 0;
    private long playbackFrames = 0;
    private int playbackPeak = 0;
    private BluetoothProfile a2dpProxy;
    private BluetoothDevice pendingBtDevice;
    private volatile byte[] pendingBtNameEndpoint;
    private volatile String pendingBtName;
    private String pendingBtMac = "";
    private final Object btLinkLock = new Object();
    private int pendingBtLinkState = 0; /* 0 none, 1 disconnected, 2 connected */
    private byte[] pendingBtLinkEndpoint;
    private int pendingBtLinkRssi = -100;
    private int pendingBtLinkQuality = 0;
    private boolean lastBtLinkConnected = false;
    private int lastBtLinkQuality = -1;
    private int lastBtLinkRssi = -128;
    private long lastBtProbeUs = 0;
    private boolean btRssiWarned = false;
    private boolean btLookupWarned = false;
    private int btDisconnectProbes = 0;
    private AudioRecord audioRecord;
    private Thread captureThread;
    private volatile boolean capturing = false;
    private boolean captureIsAppAudio = false;
    private MediaProjection mediaProjection;
    private boolean projectionStopped = false;
    private boolean localAudioMuted = false;
    private int savedMusicVolume = -1;
    private WifiManager.MulticastLock multicastLock;

    private static final class PcmChunk {
        final short[] samples;
        final int frames;
        final int channels;
        final int rate;
        final long timestampUs;

        PcmChunk(short[] samples, int frames, int channels, int rate, long timestampUs) {
            this.samples = samples;
            this.frames = frames;
            this.channels = channels;
            this.rate = rate;
            this.timestampUs = timestampUs;
        }
    }

    private static final class OutgoingAudio {
        final InetSocketAddress dst;
        final byte[] packet;

        OutgoingAudio(InetSocketAddress dst, byte[] packet) {
            this.dst = dst;
            this.packet = packet;
        }
    }

    private static final class PlaybackChunk {
        final short[] samples;
        final int frames;
        final int channels;
        final int rate;

        PlaybackChunk(short[] samples, int frames, int channels, int rate) {
            this.samples = samples;
            this.frames = frames;
            this.channels = channels;
            this.rate = rate;
        }
    }

    private static final class IncomingAudio {
        final byte[] addr;
        final int family;
        final int port;
        final byte[] packet;

        IncomingAudio(byte[] addr, int family, int port, byte[] packet) {
            this.addr = addr;
            this.family = family;
            this.port = port;
            this.packet = packet;
        }
    }

    public EngineRunner(Context context, Config config, StatusListener listener) {
        this(context, config, listener, 0, null);
    }

    public EngineRunner(Context context, Config config, StatusListener listener,
                        int projectionResultCode, Intent projectionData) {
        this.context = context.getApplicationContext();
        this.config = config;
        this.statusListener = listener;
        this.projectionResultCode = projectionResultCode;
        this.projectionData = projectionData;
        this.logger = AppLogger.get();
        this.prefs = context.getSharedPreferences("mesh_audio", Context.MODE_PRIVATE);
        Set<String> stored = prefs.getStringSet("pairedDevices", null);
        if (stored != null) {
            for (String s : stored) {
                try {
                    int id = Integer.parseInt(s);
                    if (id > 0 && id != config.deviceId) {
                        pairedDevices.add(id);
                    }
                } catch (NumberFormatException ignored) {
                }
            }
        }
        parseSeeds(config.peerSeeds);
    }

    public void acceptPeer(int deviceId) {
        commands.add(new int[]{1, deviceId});
    }

    public void rejectPeer(int deviceId) {
        commands.add(new int[]{2, deviceId});
    }

    public void discover() {
        commands.add(new int[]{3, 0});
    }

    public void takeLeader() {
        commands.add(new int[]{4, 0});
    }

    public void promotePeer(int deviceId) {
        commands.add(new int[]{8, deviceId});
    }

    public void toggleAudioRouting() {
        commands.add(new int[]{6, -1});
    }

    public int audioRoutingMode() {
        return routingMode;
    }

    public void setAudioRoutingMode(int mode) {
        commands.add(new int[]{6, mode});
    }

    public String getRawStatus() {
        return rawStatus;
    }

    public String getRawPeers() {
        return rawPeers;
    }

    public boolean isRoutingEnabled() {
        return routingMode != 2;
    }

    public void sendPlayerCommand(int command) {
        commands.add(new int[]{7, command});
    }

    private void receivePlayerCommand(int command) {
        int keyCode;
        switch (command) {
            case 0: keyCode = KeyEvent.KEYCODE_MEDIA_PLAY; break;
            case 1: keyCode = KeyEvent.KEYCODE_MEDIA_PAUSE; break;
            case 2: keyCode = KeyEvent.KEYCODE_MEDIA_NEXT; break;
            case 3: keyCode = KeyEvent.KEYCODE_MEDIA_PREVIOUS; break;
            case 4: keyCode = KeyEvent.KEYCODE_MEDIA_STOP; break;
            case 5: keyCode = KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE; break;
            default: return;
        }
        logger.log(AppLogger.INFO, "player", "received media command " + command);
        AudioManager am = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
        if (am != null) {
            am.dispatchMediaKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, keyCode));
            am.dispatchMediaKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, keyCode));
        }
    }

    public static String routingModeName(int mode) {
        switch (mode) {
            case 0: return "AUTO";
            case 1: return "MANUAL";
            case 2: return "OFF";
            default: return "AUTO";
        }
    }

    private String audioSourceName() {
        if (capturing && captureIsAppAudio) return "APP_MEDIA";
        if (capturing) return "MIC";
        if (config.captureAppAudio) return "APP_MEDIA_IDLE";
        if (config.captureMic) return "MIC_IDLE";
        return "NONE";
    }

    public void unpairPeer(int deviceId) {
        commands.add(new int[]{5, deviceId});
    }

    public boolean isRunning() {
        return running;
    }

    public synchronized void start() {
        if (running) {
            return;
        }
        running = true;
        engineThread = new Thread(this, "mesh-audio-engine");
        engineThread.start();
    }

    public synchronized void stop() {
        running = false;
        Thread t = engineThread;
        if (t != null && t != Thread.currentThread()) {
            try {
                t.join(2000);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private long nowUs() {
        return (System.nanoTime() - startNs) / 1000L;
    }

    private void parseSeeds(String text) {
        if (text == null || text.trim().isEmpty()) {
            return;
        }
        for (String token : text.split("[,\\s]+")) {
            if (token.isEmpty()) continue;
            int idx = token.lastIndexOf(':');
            if (idx <= 0 || idx == token.length() - 1) {
                logger.log(AppLogger.WARN, "config", "bad peer seed: " + token);
                continue;
            }
            try {
                String host = token.substring(0, idx);
                int port = Integer.parseInt(token.substring(idx + 1));
                seeds.add(new InetSocketAddress(InetAddress.getByName(host), port));
            } catch (Exception e) {
                logger.log(AppLogger.WARN, "config", "bad peer seed " + token + ": " + e);
            }
        }
    }

    @Override
    public void run() {
        startNs = System.nanoTime();
        String detectedBtName = null;
        if (config.btCapable) {
            BluetoothDevice connected = findConnectedAudioDevice();
            if (connected != null) {
                byte[] ep = parseMac(connected.getAddress());
                if (!isZeroMac(ep)) {
                    config.btEndpoint = ep;
                    try {
                        detectedBtName = connected.getName();
                    } catch (Throwable ignored) {
                    }
                    logger.log(AppLogger.INFO, "bt", "detected connected audio device "
                            + fmtMac(ep) + " (" + detectedBtName + ")");
                }
            }
        }
        logger.log(AppLogger.INFO, "main", String.format(Locale.US,
                "starting android engine device_id=%d control_port=%d audio_port=%d bt_capable=%s bt_endpoint=%s bt_quality=%d seeds=%d pair_count=%d capture_mic=%s capture_app_audio=%s playback=%s",
                config.deviceId, config.controlPort, config.audioPort, config.btCapable,
                fmtMac(config.btEndpoint), config.btQuality, seeds.size(),
                pairedDevices.size(), config.captureMic, config.captureAppAudio,
                config.playback));
        try {
            openSockets();
            nativeHandle = NativeCore.create(
                    config.deviceId, config.controlPort, config.audioPort, config.btCapable,
                    config.btEndpoint, config.heartbeatMs, config.peerTimeoutMs,
                    config.switchMarginPct, config.dwellMs, config.cooldownMs,
                    new NativeCore.Callbacks() {
                        @Override
                        public void onSendPacket(byte[] packet, int family, int port, byte[] addr) {
                            sendPacket(packet, family, port, addr);
                        }

                        @Override
                        public void onBtConnect(byte[] endpoint) {
                            connectBluetooth(endpoint);
                        }

                        @Override
                        public void onBtDisconnect() {
                            disconnectBluetooth();
                        }

                        @Override
                        public void onWritePcm(short[] samples, int frames, int channels, int sampleRate) {
                            writePcm(samples, frames, channels, sampleRate);
                        }

                        @Override
                        public void onStateChanged(int state, int role, int epoch) {
                            String st = stateName(state);
                            String rl = roleName(role);
                            logger.log(AppLogger.INFO, "state",
                                    st + " role=" + rl + " epoch=" + epoch);
                            reconcileAudioPipeline(state, role, epoch);
                            statusDirty = true;
                        }

                        @Override
                        public void onPlayerCommand(int command) {
                            receivePlayerCommand(command);
                        }

                        @Override
                        public void onAudioRouteChanged(int state, int role,
                                int gatewayId, int epoch, int mode) {
                            routingMode = mode;
                            pipelineGatewayId = gatewayId;
                            logger.log(AppLogger.INFO, "audio",
                                    "routing=" + routingModeName(mode)
                                    + " gateway=" + gatewayId + " epoch=" + epoch);
                            reconcileAudioPipeline(state, role, epoch);
                            statusDirty = true;
                        }

                        @Override
                        public void onLog(int level, String component, String message) {
                            logger.log(level, component, message);
                        }
                    });
            if (nativeHandle == 0) {
                logger.log(AppLogger.ERROR, "main", "native create failed");
                return;
            }
            for (int id : pairedDevices) {
                int prc = NativeCore.addPairedDevice(nativeHandle, id);
                if (prc != 0) {
                    logger.log(AppLogger.WARN, "paired", "add paired device " + id + " rc=" + prc);
                }
            }
            logger.log(AppLogger.INFO, "paired",
                    "loaded " + pairedDevices.size() + " paired device(s)");
            String hostname = DeviceIdentity.hostname(context);
            int nameRc = NativeCore.setLocalName(nativeHandle, hostname);
            logger.log(nameRc == 0 ? AppLogger.INFO : AppLogger.WARN,
                    "lifecycle", "local name=" + hostname + " rc=" + nameRc);
            int rc = NativeCore.up(nativeHandle);
            logger.log(rc == 0 ? AppLogger.INFO : AppLogger.ERROR, "main",
                    "native up rc=" + rc);
            if (config.btCapable) {
                boolean linked = isBtEndpointConnected(config.btEndpoint);
                String initialBtName = detectedBtName;
                if (initialBtName == null && !isZeroMac(config.btEndpoint)) {
                    initialBtName = resolveBluetoothName(config.btEndpoint);
                }
                if (!isZeroMac(config.btEndpoint) && initialBtName != null
                        && !initialBtName.trim().isEmpty()) {
                    NativeCore.setBtDeviceInfo(nativeHandle, config.btEndpoint,
                            initialBtName.trim());
                }
                int initialQuality = linked ? config.btQuality : 0;
                int initialRssi = linked ? -50 : -100;
                rc = NativeCore.onBtLink(nativeHandle, linked, config.btEndpoint,
                        initialRssi, initialQuality, nowUs());
                lastBtLinkConnected = linked;
                lastBtLinkQuality = initialQuality;
                lastBtLinkRssi = initialRssi;
                logger.log(AppLogger.INFO, "bt", "initial bt link endpoint="
                        + fmtMac(config.btEndpoint) + " linked=" + linked
                        + " quality=" + initialQuality + " rc=" + rc);
            }
            startAudioSender();
            startPlaybackThread();

            byte[] buf = new byte[2048];
            lastStatusNs = 0;
            lastStatsNs = 0;
            while (running) {
                long now = nowUs();
                receivePackets(controlSocket, buf, now);
                pollAudioAccept();
                drainIncomingAudio(now);
                drainCapture();
                drainCommands(now);
                rc = NativeCore.tick(nativeHandle, now);
                if (rc != 0 && rc != -4) {
                    logger.log(AppLogger.WARN, "main", "tick rc=" + rc);
                }
                flushPendingBtInfo();
                flushPendingBtLink(now);
                probeBluetoothLink(now);
                if (statusDirty || now - lastStatusNs >= 500_000L) {
                    lastStatusNs = now;
                    statusDirty = false;
                    refreshStatus();
                }
                if (now - lastStatsNs >= 5_000_000L) {
                    lastStatsNs = now;
                    int[] snap = NativeCore.getSnapshot(nativeHandle);
                    if (snap != null) {
                        logger.log(AppLogger.DEBUG, "stats", String.format(Locale.US,
                                "state=%s role=%s epoch=%d gateway=%d peers=%d bt_connected=%d bt_quality=%d",
                                stateName(snap[0]), roleName(snap[1]), snap[2], snap[3],
                                snap[4], snap[5], snap[6]));
                    }
                }
                sleepRemaining(now, 10_000L);
            }
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "main", "engine thread crashed: " + t);
        } finally {
            cleanup();
        }
    }

    private void sleepRemaining(long startUs, long targetUs) {
        long elapsed = nowUs() - startUs;
        long waitUs = targetUs - elapsed;
        if (waitUs > 1000L) {
            try {
                Thread.sleep(waitUs / 1000L, (int) ((waitUs % 1000L) * 1000L));
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private void openSockets() throws IOException {
        InetAddress any4 = InetAddress.getByAddress(new byte[]{0, 0, 0, 0});
        controlSocket = new DatagramSocket(null);
        controlSocket.setReuseAddress(true);
        controlSocket.bind(new InetSocketAddress(any4, config.controlPort));
        controlSocket.setBroadcast(true);
        controlSocket.setSoTimeout(1);
        audioServer = new ServerSocket();
        audioServer.setReuseAddress(true);
        audioServer.bind(new InetSocketAddress(any4, config.audioPort));
        audioServer.setSoTimeout(1);
        audioThreadsRunning = true;
        WifiManager wm = (WifiManager) context.getApplicationContext()
                .getSystemService(Context.WIFI_SERVICE);
        if (wm != null) {
            try {
                multicastLock = wm.createMulticastLock("mesh-audio");
                multicastLock.setReferenceCounted(false);
                multicastLock.acquire();
            } catch (Throwable t) {
                logger.log(AppLogger.WARN, "transport",
                        "multicast lock failed: " + t);
            }
        }
        logger.log(AppLogger.INFO, "transport", "bound IPv4 0.0.0.0 control="
                + config.controlPort + " (udp) audio=" + config.audioPort + " (tcp)");
    }

    private void receivePackets(DatagramSocket socket, byte[] buf, long nowUs) {
        if (socket == null) return;
        for (int i = 0; i < 64 && running; i++) {
            try {
                DatagramPacket p = new DatagramPacket(buf, buf.length);
                socket.receive(p);
                byte[] addr16 = new byte[16];
                byte[] raw = p.getAddress().getAddress();
                System.arraycopy(raw, 0, addr16, 0, Math.min(raw.length, 16));
                int family = raw.length == 4 ? 4 : 6;
                NativeCore.recvPacket(nativeHandle, buf, p.getLength(), addr16,
                        family, p.getPort(), nowUs);
            } catch (SocketTimeoutException e) {
                break;
            } catch (IOException e) {
                if (running) {
                    logger.log(AppLogger.WARN, "transport", "receive failed: " + e);
                }
                break;
            }
        }
    }

    private void startAudioSender() {
        audioSenderThread = new Thread(this::audioSenderLoop, "mesh-audio-audio-send");
        audioSenderThread.start();
    }

    private void pollAudioAccept() {
        if (!audioThreadsRunning || audioServer == null) return;
        for (int i = 0; i < 8 && audioThreadsRunning; i++) {
            try {
                final Socket s = audioServer.accept();
                s.setTcpNoDelay(true);
                Thread reader = new Thread(() -> audioReader(s), "mesh-audio-audio-recv");
                reader.setDaemon(true);
                reader.start();
            } catch (SocketTimeoutException e) {
                break;
            } catch (IOException e) {
                if (running) {
                    logger.log(AppLogger.DEBUG, "transport", "audio accept ended: " + e);
                }
                break;
            }
        }
    }

    private void audioReader(Socket s) {
        try (DataInputStream in = new DataInputStream(
                new BufferedInputStream(s.getInputStream()))) {
            InetSocketAddress remote = (InetSocketAddress) s.getRemoteSocketAddress();
            InetAddress remoteAddr = remote.getAddress();
            byte[] raw = remoteAddr.getAddress();
            byte[] addr16 = new byte[16];
            System.arraycopy(raw, 0, addr16, 0, Math.min(raw.length, 16));
            int family = raw.length == 4 ? 4 : 6;
            while (audioThreadsRunning) {
                int len = in.readInt();
                if (len <= 0 || len > 4096) break;
                byte[] packet = new byte[len];
                in.readFully(packet);
                audioIncoming.add(new IncomingAudio(addr16, family, remote.getPort(), packet));
            }
        } catch (IOException ignored) {
        } finally {
            try {
                s.close();
            } catch (IOException ignored) {
            }
        }
    }

    private void drainIncomingAudio(long nowUs) {
        if (nativeHandle == 0) {
            audioIncoming.clear();
            return;
        }
        IncomingAudio item;
        while ((item = audioIncoming.poll()) != null) {
            NativeCore.recvPacket(nativeHandle, item.packet, item.packet.length,
                    item.addr, item.family, item.port, nowUs);
        }
    }

    private void audioSenderLoop() {
        Socket sock = null;
        InetSocketAddress current = null;
        DataOutputStream out = null;
        while (audioThreadsRunning) {
            try {
                OutgoingAudio item = audioOutgoing.poll(100, TimeUnit.MILLISECONDS);
                if (item == null) continue;
                if (current == null || !current.equals(item.dst)) {
                    if (sock != null) {
                        try {
                            sock.close();
                        } catch (IOException ignored) {
                        }
                    }
                    sock = new Socket();
                    sock.connect(item.dst, 500);
                    sock.setTcpNoDelay(true);
                    sock.setSoTimeout(500);
                    audioSenderSocket = sock;
                    current = item.dst;
                    out = new DataOutputStream(new BufferedOutputStream(sock.getOutputStream()));
                    logger.log(AppLogger.DEBUG, "transport",
                            "audio TCP connected " + item.dst);
                }
                out.writeInt(item.packet.length);
                out.write(item.packet);
                out.flush();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            } catch (IOException e) {
                if (audioThreadsRunning) {
                    logger.log(AppLogger.DEBUG, "transport", "audio TCP send failed: " + e);
                }
                if (sock != null) {
                    try {
                        sock.close();
                    } catch (IOException ignored) {
                    }
                }
                sock = null;
                current = null;
                out = null;
            }
        }
        if (sock != null) {
            try {
                sock.close();
            } catch (IOException ignored) {
            }
        }
        audioSenderSocket = null;
    }

    private void reconcileAudioPipeline(int state, int role, int epoch) {
        boolean epochChanged = pipelineEpoch != epoch;
        pipelineState = state;
        pipelineRole = role;
        pipelineEpoch = epoch;
        boolean captureActive = routingMode != 2
                && (state == 1 || state == 2 || state == 3 || state == 4);
        if (config.captureAppAudio) {
            boolean appCaptureActive = routingMode != 2
                    && role != 2
                    && pipelineGatewayId != 0
                    && (state == 2 || state == 3 || state == 4);
            if (appCaptureActive && !capturing) {
                startAppAudioCapture();
            } else if (!appCaptureActive && capturing) {
                stopCapture();
            }
        } else if (config.captureMic && captureActive) {
            if (!capturing) startMicCapture();
        } else if (capturing) {
            stopCapture();
        }
        boolean outputActive = routingMode != 2 && role == 2 && (state == 2 || state == 3);
        if (!outputActive || epochChanged) {
            playbackQueue.clear();
            releaseAudioTrack();
        }
        logger.log(AppLogger.INFO, "audio", "pipeline state=" + stateName(state)
                + " role=" + roleName(role) + " epoch=" + epoch
                + " gateway=" + pipelineGatewayId
                + " capture=" + capturing
                + (captureIsAppAudio ? "(app-media)" : "")
                + " muted=" + localAudioMuted
                + " output=" + outputActive);
    }

    private boolean outputActive() {
        return routingMode != 2 && pipelineRole == 2
                && (pipelineState == 2 || pipelineState == 3);
    }

    private void addSubnetSweep(List<InetAddress> targets) {
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface ni = ifaces.nextElement();
                if (ni.isLoopback() || !ni.isUp()) continue;
                for (java.net.InterfaceAddress ia : ni.getInterfaceAddresses()) {
                    InetAddress local = ia.getAddress();
                    if (!(local instanceof Inet4Address)) continue;
                    byte[] raw = local.getAddress();
                    int ip = ((raw[0] & 255) << 24) | ((raw[1] & 255) << 16)
                            | ((raw[2] & 255) << 8) | (raw[3] & 255);
                    int prefix = ia.getNetworkPrefixLength();
                    if (prefix < 24) prefix = 24;
                    if (prefix > 30) prefix = 30;
                    int mask = 0xFFFFFFFF << (32 - prefix);
                    int network = ip & mask;
                    int hosts = 1 << (32 - prefix);
                    for (int h = 1; h < hosts - 1; h++) {
                        int addr = network | h;
                        byte[] b = new byte[]{
                                (byte) (addr >>> 24), (byte) (addr >>> 16),
                                (byte) (addr >>> 8), (byte) addr};
                        InetAddress cand = InetAddress.getByAddress(b);
                        if (!targets.contains(cand)) {
                            targets.add(cand);
                        }
                    }
                }
            }
        } catch (Exception ignored) {
        }
    }

    private void sendPacket(byte[] packet, int family, int port, byte[] addr) {
        if (packet == null || addr == null) return;
        boolean isAudio = packet.length > 5 && packet[5] == 0x05;
        if (isAudio) {
            try {
                byte[] ip = family == 4 ? Arrays.copyOf(addr, 4) : addr;
                InetSocketAddress dst = new InetSocketAddress(InetAddress.getByAddress(ip), port);
                if (!audioOutgoing.offer(new OutgoingAudio(dst, packet))) {
                    audioOutgoing.poll();
                    audioOutgoing.offer(new OutgoingAudio(dst, packet));
                }
            } catch (Exception e) {
                logger.log(AppLogger.DEBUG, "transport", "audio queue failed: " + e);
            }
            return;
        }
        DatagramSocket socket = controlSocket;
        if (socket == null) return;
        try {
            boolean broadcast = family == 4 && addr.length >= 4
                    && (addr[0] & 0xFF) == 0xFF && (addr[1] & 0xFF) == 0xFF
                    && (addr[2] & 0xFF) == 0xFF && (addr[3] & 0xFF) == 0xFF;
            if (broadcast) {
                boolean any = false;
                List<InetAddress> targets = new ArrayList<>();
                try {
                    targets.add(InetAddress.getByAddress(new byte[]{(byte) 255, (byte) 255, (byte) 255, (byte) 255}));
                } catch (IOException ignored) {
                }
                try {
                    Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
                    while (ifaces != null && ifaces.hasMoreElements()) {
                        NetworkInterface ni = ifaces.nextElement();
                        if (ni.isLoopback() || !ni.isUp()) continue;
                        for (java.net.InterfaceAddress ia : ni.getInterfaceAddresses()) {
                            InetAddress b = ia.getBroadcast();
                            if (b instanceof Inet4Address && !targets.contains(b)) {
                                targets.add(b);
                            }
                        }
                    }
                } catch (Exception ignored) {
                }
                boolean sweep = packet.length > 6 && packet[5] == 0x01 && (packet[6] & 0x08) == 0;
                int sentCount = 0;
                for (InetAddress baddr : targets) {
                    try {
                        socket.send(new DatagramPacket(packet, packet.length, baddr, port));
                        any = true;
                        sentCount++;
                    } catch (IOException e) {
                        logger.log(AppLogger.DEBUG, "transport",
                                "broadcast send failed port=" + port + " to "
                                        + baddr.getHostAddress() + ": " + e);
                    }
                }
                if (sweep) {
                    List<InetAddress> sweepTargets = new ArrayList<>();
                    addSubnetSweep(sweepTargets);
                    if (!sweepTargets.isEmpty()) {
                        try (DatagramSocket sweepSocket = new DatagramSocket()) {
                            sweepSocket.setBroadcast(true);
                            int sweepSent = 0;
                            for (InetAddress t : sweepTargets) {
                                try {
                                    sweepSocket.send(new DatagramPacket(
                                            packet, packet.length, t, port));
                                    sweepSent++;
                                } catch (IOException ignored) {
                                }
                            }
                            if (sweepSent > 0) {
                                any = true;
                                logger.log(AppLogger.DEBUG, "transport",
                                        "subnet sweep sent " + sweepSent
                                                + " HELLO packets port=" + port);
                            }
                        } catch (IOException e) {
                            logger.log(AppLogger.DEBUG, "transport",
                                    "subnet sweep socket failed: " + e);
                        }
                    }
                }
                if (sentCount > 0) {
                    logger.log(AppLogger.DEBUG, "transport",
                            "sent HELLO/broadcast to " + sentCount + " target(s), port=" + port);
                }
                for (InetSocketAddress seed : seeds) {
                    InetSocketAddress target = seed;
                    try {
                        socket.send(new DatagramPacket(packet, packet.length,
                                target.getAddress(), target.getPort()));
                        any = true;
                    } catch (IOException ignored) {
                    }
                }
                if (!any && !seeds.isEmpty()) {
                    logger.log(AppLogger.DEBUG, "transport",
                            "broadcast/send failed port=" + port);
                }
            } else {
                byte[] ip = family == 4 ? Arrays.copyOf(addr, 4) : addr;
                InetAddress target = InetAddress.getByAddress(ip);
                socket.send(new DatagramPacket(packet, packet.length, target, port));
            }
        } catch (Exception e) {
            logger.log(AppLogger.DEBUG, "transport", "send failed port=" + port + ": " + e);
        }
    }

    private void drainCommands(long now) {
        if (nativeHandle == 0) {
            commands.clear();
            return;
        }
        int[] cmd;
        while ((cmd = commands.poll()) != null) {
            int op = cmd[0];
            int id = cmd[1];
            int rc;
            switch (op) {
                case 1:
                    rc = NativeCore.acceptDevice(nativeHandle, id, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "membership", "accept device=" + id + " rc=" + rc);
                    if (rc == 0 && id > 0 && id != config.deviceId
                            && pairedDevices.add(id)) {
                        savePaired();
                    }
                    break;
                case 2:
                    rc = NativeCore.rejectDevice(nativeHandle, id, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "membership", "reject device=" + id + " rc=" + rc);
                    break;
                case 3:
                    rc = NativeCore.discover(nativeHandle, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "discovery", "search rc=" + rc);
                    break;
                case 4:
                    rc = NativeCore.takeLeader(nativeHandle, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "election", "take leader rc=" + rc);
                    break;
                case 5:
                    rc = NativeCore.unpairDevice(nativeHandle, id, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "membership", "unpair device=" + id + " rc=" + rc);
                    if (rc == 0 && pairedDevices.remove(id)) {
                        savePaired();
                    }
                    break;
                case 6: {
                    int target = id < 0 ? (routingMode + 1) % 3 : id;
                    rc = NativeCore.setAudioRoutingMode(nativeHandle, target, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "audio", "audio routing mode=" + routingModeName(target)
                            + " rc=" + rc);
                    break;
                }
                case 7:
                    rc = NativeCore.sendPlayerCommand(nativeHandle, id, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "player", "send player command=" + id + " rc=" + rc);
                    break;
                case 8:
                    rc = NativeCore.requestPromote(nativeHandle, id, now);
                    logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                            "election", "promote peer=" + id + " rc=" + rc);
                    break;
                case 9:
                    if (capturing) stopCapture();
                    releaseMediaProjection();
                    logger.log(AppLogger.INFO, "audio",
                            "media capture session closed");
                    break;
                default:
                    break;
            }
            statusDirty = true;
        }
    }

    private void savePaired() {
        Set<String> values = new HashSet<>();
        for (int id : pairedDevices) {
            values.add(String.valueOf(id));
        }
        prefs.edit().putStringSet("pairedDevices", values).apply();
        logger.log(AppLogger.INFO, "paired", "saved paired devices " + pairedDevices);
    }

    private void syncPaired(List<PeerInfo> peers) {
        if (peers == null) return;
        boolean changed = false;
        for (PeerInfo peer : peers) {
            if (peer.trusted && peer.id > 0 && peer.id != config.deviceId
                    && pairedDevices.add(peer.id)) {
                changed = true;
            }
        }
        if (changed) {
            savePaired();
        }
    }

    private static String formatIp(boolean ipv6, int w0, int w1, int w2, int w3) {
        if (!ipv6) {
            return ((w0 >>> 24) & 255) + "." + ((w0 >>> 16) & 255) + "."
                    + ((w0 >>> 8) & 255) + "." + (w0 & 255);
        }
        int[] words = {w0, w1, w2, w3};
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 4; i++) {
            if (i > 0) sb.append(':');
            sb.append(Integer.toHexString((words[i] >>> 16) & 0xffff));
            sb.append(':');
            sb.append(Integer.toHexString(words[i] & 0xffff));
        }
        return sb.toString();
    }

    private static List<PeerInfo> parsePeers(int[] flat, String[] names) {
        List<PeerInfo> out = new ArrayList<>();
        if (flat == null) return out;
        int idx = 0;
        for (int off = 0; off + 15 < flat.length; off += 16, idx++) {
            PeerInfo p = new PeerInfo();
            p.id = flat[off];
            if (names != null && idx < names.length && names[idx] != null
                    && !names[idx].isEmpty()) {
                p.name = names[idx];
            } else {
                p.name = "Peer #" + p.id;
            }
            p.trusted = flat[off + 1] != 0;
            p.joinRequested = flat[off + 2] != 0;
            p.btCapable = flat[off + 3] != 0;
            p.quality = flat[off + 4];
            p.role = flat[off + 5];
            p.state = flat[off + 6];
            p.controlPort = flat[off + 7];
            p.audioPort = flat[off + 8];
            int family = flat[off + 9];
            p.ip = formatIp(family == 6, flat[off + 10], flat[off + 11],
                    flat[off + 12], flat[off + 13]);
            p.latencyUs = (flat[off + 14] & 0xFFFFFFFFL);
            p.pairingOut = flat[off + 15] != 0;
            out.add(p);
        }
        out.sort((a, b) -> Integer.compare(a.id, b.id));
        return out;
    }

    private static String localAddresses() {
        List<String> addrs = new ArrayList<>();
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface ni = ifaces.nextElement();
                if (ni.isLoopback() || !ni.isUp()) continue;
                Enumeration<InetAddress> ia = ni.getInetAddresses();
                while (ia.hasMoreElements()) {
                    InetAddress a = ia.nextElement();
                    if (a instanceof Inet4Address && !a.isLoopbackAddress()) {
                        String s = a.getHostAddress();
                        if (s != null && !addrs.contains(s)) addrs.add(s);
                    }
                }
            }
        } catch (Exception ignored) {
        }
        if (addrs.isEmpty()) return "0.0.0.0";
        return String.join(",", addrs);
    }

    private void refreshStatus() {
        if (nativeHandle == 0) return;
        int[] snap = NativeCore.getSnapshot(nativeHandle);
        if (snap == null || snap.length < 8) return;
        int[] flatPeers = NativeCore.getPeers(nativeHandle);
        String[] names = NativeCore.getPeerNames(nativeHandle);
        List<PeerInfo> peers = parsePeers(flatPeers, names);
        syncPaired(peers);
        publishStatus(snap, peers);
    }

    private void publishStatus(int[] snap, List<PeerInfo> peers) {
        int state = snap[0];
        int role = snap[1];
        int epoch = snap[2];
        int gateway = snap[3];
        int peerCount = snap[4];
        int btConnected = snap[5];
        int btQuality = snap[6];
        int trustedCount = snap[7];
        String group = "standalone";
        if (peerCount > 0 && trustedCount <= 1) {
            group = "waiting for acceptance";
        } else if (peerCount > 0) {
            group = "joined";
        }
        StringBuilder graph = new StringBuilder();
        graph.append("Audio routing: ").append(routingModeName(routingMode));
        if (routingMode == 2) {
            graph.append(" (stopped)");
        } else if (gateway == 0) {
            graph.append(" (no gateway)");
        } else {
            boolean localGateway = role == 2 && gateway == config.deviceId;
            String localName = DeviceIdentity.hostname(context);
            String gwName = localGateway ? localName : null;
            if (!localGateway) {
                for (PeerInfo p : peers) {
                    if (p.id == gateway && p.name != null && !p.name.isEmpty()) {
                        gwName = p.name;
                        break;
                    }
                }
            }
            if (gwName == null) gwName = "#" + gateway;
            if (!localGateway) {
                graph.append('\n').append(localName).append(" --> ").append(gwName);
            }
            for (PeerInfo p : peers) {
                if (p.trusted && p.id != config.deviceId && p.id != gateway) {
                    String pn = (p.name != null && !p.name.isEmpty())
                            ? p.name : ("#" + p.id);
                    graph.append('\n').append(pn).append(" --> ").append(gwName);
                }
            }
            if (localGateway && graph.indexOf("\n") < 0) {
                graph.append(" (").append(localName).append(" gateway, no peers)");
            }
        }
        String ownInfo = "Peer ID: " + config.deviceId
                + "  (hostname: " + DeviceIdentity.hostname(context) + ")\n"
                + "Local IP: " + localAddresses() + "\n"
                + "Ports: " + config.controlPort + " / " + config.audioPort
                + "  (control / audio)\n"
                + "Status: " + stateName(state) + "\n"
                + "Role: " + roleName(role) + "  Epoch: " + epoch + "\n"
                + "Gateway: " + (gateway == 0 ? "none" : gateway)
                + "  Trusted: " + trustedCount + "\n"
                + "Group: " + group
                + "  BT: " + (btConnected != 0 ? "on" : "off")
                + " " + btQuality + "%\n" + graph;
        StringBuilder sb = new StringBuilder();
        sb.append("State: ").append(stateName(state)).append('\n');
        sb.append("Role: ").append(roleName(role)).append('\n');
        sb.append("Epoch: ").append(epoch).append('\n');
        sb.append("Gateway: ").append(gateway == 0 ? "none" : gateway).append('\n');
        sb.append("Trusted members: ").append(trustedCount).append('\n');
        sb.append("Group: ").append(group).append('\n');
        sb.append("BT link: ").append(btConnected != 0 ? "connected" : "disconnected")
                .append(", quality ").append(btQuality).append("%\n");
        sb.append("Audio routing: ").append(routingModeName(routingMode)).append("\n");
        sb.append(graph);
        sb.append("Peers: ").append(peers.size()).append(" known\n");
        sb.append("Log file: ").append(logger.getLogFile().getAbsolutePath());
        StringBuilder raw = new StringBuilder();
        raw.append("STATE ").append(stateName(state)).append('\n')
                .append("ROLE ").append(roleName(role)).append('\n')
                .append("EPOCH ").append(epoch).append('\n')
                .append("GATEWAY ").append(gateway).append('\n')
                .append("PEERS ").append(peers.size()).append('\n')
                .append("TRUSTED ").append(trustedCount).append('\n')
                .append("BT_CAPABLE ").append(config.btCapable ? 1 : 0).append('\n')
                .append("BT_CONNECTED ").append(btConnected).append('\n')
                .append("BT_QUALITY ").append(btQuality).append('\n')
                .append("ELIGIBLE ").append(routingMode != 2 ? 1 : 0).append('\n')
                .append("AUDIO_ROUTING ").append(routingMode != 2 ? 1 : 0).append('\n')
                .append("AUDIO_MODE ").append(routingModeName(routingMode)).append('\n')
                .append("AUDIO_SOURCE ").append(audioSourceName()).append('\n')
                .append("AUDIO_MUTED ").append(localAudioMuted ? 1 : 0).append('\n')
                .append("DEVICE_ID ").append(config.deviceId).append('\n')
                .append("HOSTNAME ").append(DeviceIdentity.hostname(context)).append('\n')
                .append("CONTROL_PORT ").append(config.controlPort).append('\n')
                .append("AUDIO_PORT ").append(config.audioPort).append('\n')
                .append("LOCAL_IP ").append(localAddresses()).append('\n');
        rawStatus = raw.toString();
        StringBuilder rawP = new StringBuilder();
        for (PeerInfo p : peers) {
            rawP.append("PEER ").append(p.id)
                    .append(" trusted=").append(p.trusted ? 1 : 0)
                    .append(" join=").append(p.joinRequested ? 1 : 0)
                    .append(" pairing_out=").append(p.pairingOut ? 1 : 0)
                    .append(" bt=").append(p.btCapable ? 1 : 0)
                    .append(" quality=").append(p.quality)
                    .append(" role=").append(roleName(p.role))
                    .append(" state=").append(stateName(p.state))
                    .append(" family=4 ip=").append(p.ip)
                    .append(" control=").append(p.controlPort)
                    .append(" audio=").append(p.audioPort)
                    .append(" latency_us=").append(p.latencyUs)
                    .append(" name=").append(p.name == null ? "" : p.name)
                    .append('\n');
        }
        rawPeers = rawP.toString();
        if (statusListener != null) {
            statusListener.onStatus(ownInfo, sb.toString(), peers);
        }
    }

    public static String fmtMac(byte[] ep) {
        if (ep == null || ep.length < 6) return "00:00:00:00:00:00";
        return String.format(Locale.US, "%02X:%02X:%02X:%02X:%02X:%02X",
                ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]);
    }

    public static byte[] parseMac(String text) {
        byte[] out = new byte[6];
        if (text == null) return out;
        String[] parts = text.trim().split("[:-]");
        if (parts.length != 6) return out;
        try {
            for (int i = 0; i < 6; i++) {
                out[i] = (byte) Integer.parseInt(parts[i], 16);
            }
        } catch (NumberFormatException ignored) {
        }
        return out;
    }

    private static boolean isZeroMac(byte[] ep) {
        if (ep == null || ep.length < 6) return true;
        for (int i = 0; i < 6; i++) if (ep[i] != 0) return false;
        return true;
    }

    private BluetoothDevice findConnectedAudioDevice() {
        if (Build.VERSION.SDK_INT >= 31
                && context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            return null;
        }
        BluetoothProfile proxy = a2dpProxy;
        if (proxy != null) {
            try {
                List<BluetoothDevice> devices = proxy.getConnectedDevices();
                if (devices != null && !devices.isEmpty()) return devices.get(0);
            } catch (Throwable ignored) {
            }
        }
        try {
            BluetoothManager bm = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
            BluetoothAdapter adapter = bm == null ? null : bm.getAdapter();
            if (adapter == null || !adapter.isEnabled()) return null;
            List<BluetoothDevice> connected = bm.getConnectedDevices(BluetoothProfile.A2DP);
            if (connected != null && !connected.isEmpty()) return connected.get(0);
        } catch (Throwable t) {
            if (!btLookupWarned) {
                btLookupWarned = true;
                logger.log(AppLogger.DEBUG, "bt", "connected audio lookup unavailable: " + t);
            }
        }
        return null;
    }

    private boolean isBtEndpointConnected(byte[] endpoint) {
        Boolean state = btEndpointConnectionState(endpoint);
        return Boolean.TRUE.equals(state);
    }

    /** Returns TRUE connected, FALSE disconnected, null when platform lookup unavailable. */
    private Boolean btEndpointConnectionState(byte[] endpoint) {
        if (isZeroMac(endpoint)) return Boolean.FALSE;
        String want = fmtMac(endpoint);
        if (Build.VERSION.SDK_INT >= 31
                && context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            return null;
        }
        BluetoothProfile proxy = a2dpProxy;
        if (proxy != null) {
            try {
                List<BluetoothDevice> devices = proxy.getConnectedDevices();
                if (devices != null) {
                    for (BluetoothDevice d : devices) {
                        if (d != null && d.getAddress() != null
                                && fmtMac(parseMac(d.getAddress())).equalsIgnoreCase(want)) {
                            return Boolean.TRUE;
                        }
                    }
                    if (pendingBtDevice != null && pendingBtDevice.getAddress() != null
                            && fmtMac(parseMac(pendingBtDevice.getAddress()))
                            .equalsIgnoreCase(want)) {
                        int cs = proxy.getConnectionState(pendingBtDevice);
                        if (cs == BluetoothProfile.STATE_CONNECTING
                                || cs == BluetoothProfile.STATE_DISCONNECTING) {
                            return null;
                        }
                    }
                    return Boolean.FALSE;
                }
            } catch (Throwable t) {
                if (!btLookupWarned) {
                    btLookupWarned = true;
                    logger.log(AppLogger.DEBUG, "bt", "A2DP proxy state unavailable: " + t);
                }
            }
        }
        try {
            BluetoothManager bm = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
            BluetoothAdapter adapter = bm == null ? null : bm.getAdapter();
            if (adapter == null || !adapter.isEnabled()) return Boolean.FALSE;
            List<BluetoothDevice> connected = bm.getConnectedDevices(BluetoothProfile.A2DP);
            if (connected == null) return null;
            for (BluetoothDevice d : connected) {
                if (d != null && d.getAddress() != null
                        && fmtMac(parseMac(d.getAddress())).equalsIgnoreCase(want)) {
                    return Boolean.TRUE;
                }
            }
            return Boolean.FALSE;
        } catch (Throwable t) {
            if (!btLookupWarned) {
                btLookupWarned = true;
                logger.log(AppLogger.DEBUG, "bt", "connected audio lookup unavailable: " + t);
            }
            return null;
        }
    }

    private static int rssiToQuality(int rssi) {
        return Math.max(0, Math.min(100, ((rssi + 90) * 100) / 60));
    }

    private Integer readBluetoothRssi(BluetoothDevice device) {
        if (device == null) return null;
        try {
            Method m = device.getClass().getMethod("getRssi");
            Object v = m.invoke(device);
            int rssi;
            if (v instanceof Number) rssi = ((Number) v).intValue();
            else return null;
            if (rssi >= -110 && rssi <= -1) return rssi;
        } catch (Throwable t) {
            if (!btRssiWarned) {
                btRssiWarned = true;
                logger.log(AppLogger.DEBUG, "bt",
                        "device RSSI unavailable; using configured quality: " + t);
            }
        }
        return null;
    }

    private void queueBtLink(boolean connected, byte[] endpoint, int rssi, int quality) {
        synchronized (btLinkLock) {
            pendingBtLinkEndpoint = endpoint == null ? new byte[6] : endpoint.clone();
            pendingBtLinkRssi = rssi;
            pendingBtLinkQuality = Math.max(0, Math.min(100, quality));
            pendingBtLinkState = connected ? 2 : 1;
        }
    }

    private void flushPendingBtLink(long nowUs) {
        int state;
        byte[] endpoint;
        int rssi;
        int quality;
        synchronized (btLinkLock) {
            state = pendingBtLinkState;
            if (state == 0) return;
            endpoint = pendingBtLinkEndpoint == null ? new byte[6] : pendingBtLinkEndpoint;
            rssi = pendingBtLinkRssi;
            quality = pendingBtLinkQuality;
            pendingBtLinkState = 0;
            pendingBtLinkEndpoint = null;
        }
        boolean connected = state == 2;
        NativeCore.onBtLink(nativeHandle, connected, endpoint, rssi, quality, nowUs);
        lastBtLinkConnected = connected;
        lastBtLinkRssi = rssi;
        lastBtLinkQuality = quality;
        btDisconnectProbes = 0;
        logger.log(AppLogger.INFO, "bt", "link state=" + connected
                + " rssi=" + rssi + " quality=" + quality
                + " endpoint=" + fmtMac(endpoint));
    }

    private void probeBluetoothLink(long nowUs) {
        if (!config.btCapable || isZeroMac(config.btEndpoint)) return;
        if (nowUs - lastBtProbeUs < 2_000_000L) return;
        lastBtProbeUs = nowUs;
        Boolean state = btEndpointConnectionState(config.btEndpoint);
        if (state == null) return;
        boolean connected = state;
        if (!connected && lastBtLinkConnected) {
            btDisconnectProbes++;
            if (btDisconnectProbes < 3) return;
        }
        if (connected) btDisconnectProbes = 0;
        BluetoothDevice dev = null;
        if (connected) {
            BluetoothDevice current = findConnectedAudioDevice();
            if (current != null && current.getAddress() != null
                    && fmtMac(parseMac(current.getAddress()))
                    .equalsIgnoreCase(fmtMac(config.btEndpoint))) {
                dev = current;
            }
        }
        int rssi = -100;
        int quality = 0;
        if (connected) {
            Integer measured = readBluetoothRssi(dev);
            if (measured != null) {
                rssi = measured;
                quality = rssiToQuality(measured);
            } else {
                rssi = -50;
                quality = config.btQuality;
            }
        }
        if (connected != lastBtLinkConnected || rssi != lastBtLinkRssi
                || quality != lastBtLinkQuality) {
            NativeCore.onBtLink(nativeHandle, connected, config.btEndpoint,
                    rssi, quality, nowUs);
            boolean changed = connected != lastBtLinkConnected;
            lastBtLinkConnected = connected;
            lastBtLinkRssi = rssi;
            lastBtLinkQuality = quality;
            logger.log(changed ? AppLogger.INFO : AppLogger.DEBUG, "bt",
                    "probe connected=" + connected + " rssi=" + rssi
                    + " quality=" + quality);
        }
    }

    private String resolveBluetoothName(byte[] endpoint) {
        if (Build.VERSION.SDK_INT >= 31
                && context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            return null;
        }
        try {
            BluetoothManager bm = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
            BluetoothAdapter adapter = bm == null ? null : bm.getAdapter();
            if (adapter == null) return null;
            String name = adapter.getRemoteDevice(fmtMac(endpoint)).getName();
            return name == null || name.trim().isEmpty() ? null : name.trim();
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "bt", "resolve name failed: " + t);
            return null;
        }
    }

    private void flushPendingBtInfo() {
        byte[] endpoint = pendingBtNameEndpoint;
        String name = pendingBtName;
        if (endpoint == null || name == null) return;
        pendingBtNameEndpoint = null;
        pendingBtName = null;
        int rc = NativeCore.setBtDeviceInfo(nativeHandle, endpoint, name);
        logger.log(rc == 0 ? AppLogger.INFO : AppLogger.WARN,
                "bt", "shared device name=" + name + " rc=" + rc);
    }

    private void connectBluetooth(byte[] endpoint) {
        String mac = fmtMac(endpoint);
        logger.log(AppLogger.INFO, "bt", "connect request " + mac);
        if (Build.VERSION.SDK_INT >= 31
                && context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            logger.log(AppLogger.ERROR, "bt", "BLUETOOTH_CONNECT permission not granted");
            return;
        }
        BluetoothManager bm = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
        BluetoothAdapter adapter = bm == null ? null : bm.getAdapter();
        if (adapter == null || !adapter.isEnabled()) {
            logger.log(AppLogger.WARN, "bt", "Bluetooth adapter unavailable/disabled");
            return;
        }
        try {
            config.btEndpoint = endpoint.clone();
            BluetoothDevice device = adapter.getRemoteDevice(mac);
            pendingBtDevice = device;
            pendingBtMac = mac;
            try {
                String name = device.getName();
                if (name != null && !name.trim().isEmpty()) {
                    pendingBtNameEndpoint = endpoint.clone();
                    pendingBtName = name.trim();
                }
            } catch (Throwable t) {
                logger.log(AppLogger.WARN, "bt", "device name lookup failed: " + t);
            }
            adapter.getProfileProxy(context, new BluetoothProfile.ServiceListener() {
                @Override
                public void onServiceConnected(int profile, BluetoothProfile proxy) {
                    if (profile != BluetoothProfile.A2DP) return;
                    a2dpProxy = proxy;
                    try {
                        Method connect = proxy.getClass().getMethod("connect", BluetoothDevice.class);
                        Object r = connect.invoke(proxy, device);
                        logger.log(AppLogger.INFO, "bt", "A2DP connect result=" + r);
                        if (Boolean.TRUE.equals(r)) {
                            Integer measured = readBluetoothRssi(device);
                            int rssi = measured != null ? measured : -50;
                            int quality = measured != null
                                    ? rssiToQuality(measured) : config.btQuality;
                            queueBtLink(true, endpoint, rssi, quality);
                        }
                    } catch (Throwable t) {
                        logger.log(AppLogger.WARN, "bt", "A2DP connect failed: " + t);
                    }
                }

                @Override
                public void onServiceDisconnected(int profile) {
                    logger.log(AppLogger.WARN, "bt", "A2DP service disconnected profile=" + profile);
                }
            }, BluetoothProfile.A2DP);
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "bt", "connect failed: " + t);
        }
    }

    private void disconnectBluetooth() {
        logger.log(AppLogger.INFO, "bt", "disconnect request " + pendingBtMac);
        byte[] ep = parseMac(pendingBtMac);
        if (a2dpProxy == null || pendingBtDevice == null) {
            queueBtLink(false, ep, -100, 0);
            return;
        }
        if (Build.VERSION.SDK_INT >= 31
                && context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                != PackageManager.PERMISSION_GRANTED) {
            logger.log(AppLogger.ERROR, "bt", "BLUETOOTH_CONNECT permission not granted");
            return;
        }
        try {
            Method disconnect = a2dpProxy.getClass().getMethod("disconnect", BluetoothDevice.class);
            Object r = disconnect.invoke(a2dpProxy, pendingBtDevice);
            logger.log(AppLogger.INFO, "bt", "A2DP disconnect result=" + r);
            queueBtLink(false, ep, -100, 0);
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "bt", "A2DP disconnect failed: " + t);
        }
    }

    private void startPlaybackThread() {
        playbackRunning = true;
        playbackThread = new Thread(this::playbackLoop, "mesh-audio-playback");
        playbackThread.start();
    }

    private void playbackLoop() {
        while (playbackRunning) {
            PlaybackChunk chunk;
            try {
                chunk = playbackQueue.poll(100, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            if (chunk == null) continue;
            synchronized (playbackLock) {
                if (!playbackRunning || !outputActive() || !config.playback) continue;
                try {
                    writeChunkLocked(chunk);
                } catch (Throwable t) {
                    if (!audioErrorLogged) {
                        audioErrorLogged = true;
                        logger.log(AppLogger.ERROR, "audio", "playback failed: " + t);
                    }
                }
            }
        }
    }

    private void writeChunkLocked(PlaybackChunk chunk) {
        int channels = chunk.channels;
        int sampleRate = chunk.rate;
        if (audioTrack == null || trackChannels != channels || trackRate != sampleRate) {
            releaseAudioTrack();
            int channelMask = channels == 1
                    ? AudioFormat.CHANNEL_OUT_MONO : AudioFormat.CHANNEL_OUT_STEREO;
            int min = AudioTrack.getMinBufferSize(sampleRate, channelMask,
                    AudioFormat.ENCODING_PCM_16BIT);
            int bufferSize = Math.max(min, sampleRate / 5 * channels * 2);
            AudioAttributes attrs = new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build();
            AudioFormat format = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(channelMask)
                    .build();
            audioTrack = new AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(format)
                    .setBufferSizeInBytes(bufferSize)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build();
            audioTrack.play();
            trackChannels = channels;
            trackRate = sampleRate;
            audioErrorLogged = false;
            logger.log(AppLogger.INFO, "audio", "playback track open rate="
                    + sampleRate + " channels=" + channels + " buffer=" + bufferSize);
        }
        int count = chunk.frames * channels;
        playbackWrites++;
        playbackFrames += chunk.frames;
        if (playbackWrites <= 50 || (playbackWrites % 500) == 0) {
            int peak = 0;
            for (int i = 0; i < count; i++) {
                int v = Math.abs((int) chunk.samples[i]);
                if (v > peak) peak = v;
            }
            playbackPeak = peak;
            logger.log(AppLogger.DEBUG, "audio", String.format(Locale.US,
                    "pcm write=%d frames=%d total_frames=%d peak=%d",
                    playbackWrites, chunk.frames, playbackFrames, peak));
        }
        int written = audioTrack.write(chunk.samples, 0, count);
        if (written < 0 && !audioErrorLogged) {
            audioErrorLogged = true;
            logger.log(AppLogger.ERROR, "audio", "AudioTrack write error=" + written);
        }
    }

    private void writePcm(short[] samples, int frames, int channels, int sampleRate) {
        if (!config.playback || !outputActive() || frames <= 0) {
            return;
        }
        PlaybackChunk chunk = new PlaybackChunk(samples, frames, channels, sampleRate);
        if (!playbackQueue.offer(chunk)) {
            playbackQueue.poll();
            playbackQueue.offer(chunk);
        }
    }

    private void releaseAudioTrack() {
        synchronized (playbackLock) {
            if (audioTrack != null) {
                try {
                    audioTrack.stop();
                } catch (Throwable ignored) {
                }
                try {
                    audioTrack.release();
                } catch (Throwable ignored) {
                }
                audioTrack = null;
            }
            trackChannels = 0;
            trackRate = 0;
        }
    }

    private void stopPlaybackThread() {
        playbackRunning = false;
        Thread t = playbackThread;
        if (t != null) {
            t.interrupt();
            try {
                t.join(1000);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
            playbackThread = null;
        }
        playbackQueue.clear();
    }

    private void startMicCapture() {
        if (Build.VERSION.SDK_INT >= 23
                && context.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            logger.log(AppLogger.ERROR, "audio", "RECORD_AUDIO permission not granted");
            return;
        }
        try {
            int min = AudioRecord.getMinBufferSize(SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
            int buffer = Math.max(min, SAMPLE_RATE / 5);
            AudioRecord record = new AudioRecord(MediaRecorder.AudioSource.MIC, SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, buffer);
            if (!startCaptureRecord(record, CAPTURE_CHANNELS, "mic", false)) {
                record.release();
            }
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "audio", "capture start failed: " + t);
        }
    }

    private void startAppAudioCapture() {
        if (Build.VERSION.SDK_INT < 29) {
            logger.log(AppLogger.ERROR, "audio",
                    "app media capture requires Android 10 (API 29)");
            return;
        }
        if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            logger.log(AppLogger.ERROR, "audio", "RECORD_AUDIO permission not granted");
            return;
        }
        if (!ensureMediaProjection()) return;
        try {
            AudioPlaybackCaptureConfiguration captureConfig =
                    new AudioPlaybackCaptureConfiguration.Builder(mediaProjection)
                            .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                            .addMatchingUsage(AudioAttributes.USAGE_GAME)
                            .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                            .excludeUid(Process.myUid())
                            .build();
            AudioRecord record = null;
            int channels = APP_CAPTURE_CHANNELS;
            try {
                record = buildPlaybackRecord(captureConfig, channels);
            } catch (Throwable stereoError) {
                logger.log(AppLogger.WARN, "audio",
                        "stereo app capture unavailable, trying mono: " + stereoError);
                channels = CAPTURE_CHANNELS;
                record = buildPlaybackRecord(captureConfig, channels);
            }
            if (!startCaptureRecord(record, channels, "app-media", true)) {
                record.release();
            }
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "audio", "app capture start failed: " + t);
        }
    }

    private AudioRecord buildPlaybackRecord(
            AudioPlaybackCaptureConfiguration captureConfig, int channels) {
        int channelMask = channels == 1
                ? AudioFormat.CHANNEL_IN_MONO : AudioFormat.CHANNEL_IN_STEREO;
        int min = AudioRecord.getMinBufferSize(SAMPLE_RATE, channelMask,
                AudioFormat.ENCODING_PCM_16BIT);
        int buffer = Math.max(min, SAMPLE_RATE / 10 * channels * 2);
        AudioFormat format = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(SAMPLE_RATE)
                .setChannelMask(channelMask)
                .build();
        return new AudioRecord.Builder()
                .setAudioPlaybackCaptureConfig(captureConfig)
                .setAudioFormat(format)
                .setBufferSizeInBytes(buffer)
                .build();
    }

    private boolean startCaptureRecord(AudioRecord record, int channels,
                                       String source, boolean appAudio) {
        if (record == null || record.getState() != AudioRecord.STATE_INITIALIZED) {
            logger.log(AppLogger.ERROR, "audio", "AudioRecord init failed source=" + source);
            return false;
        }
        try {
            record.startRecording();
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "audio",
                    "AudioRecord start failed source=" + source + ": " + t);
            return false;
        }
        audioRecord = record;
        captureIsAppAudio = appAudio;
        if (appAudio) muteLocalMediaPlayback();
        capturing = true;
        try {
            captureThread = new Thread(() -> captureLoop(record, channels),
                    "mesh-audio-capture");
            captureThread.start();
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "audio",
                    "capture thread start failed source=" + source + ": " + t);
            capturing = false;
            audioRecord = null;
            if (captureIsAppAudio) {
                captureIsAppAudio = false;
                unmuteLocalMediaPlayback();
            }
            try {
                record.stop();
            } catch (Throwable ignored) {
            }
            return false;
        }
        logger.log(AppLogger.INFO, "audio", "capture started source=" + source
                + " rate=" + SAMPLE_RATE + " channels=" + channels
                + " muted=" + localAudioMuted);
        return true;
    }

    private void captureLoop(AudioRecord record, int channels) {
        int framesPerRead = SAMPLE_RATE / 100;
        short[] buf = new short[framesPerRead * channels];
        long chunks = 0;
        long totalFrames = 0;
        while (capturing) {
            int n;
            try {
                n = record.read(buf, 0, buf.length);
            } catch (Throwable t) {
                if (capturing) {
                    logger.log(AppLogger.ERROR, "audio", "AudioRecord read failed: " + t);
                    commands.add(new int[]{9, 0});
                }
                break;
            }
            if (n > 0) {
                int frames = n / channels;
                if (frames <= 0) continue;
                int sampleCount = frames * channels;
                short[] copy = Arrays.copyOf(buf, sampleCount);
                captureQueue.add(new PcmChunk(copy, frames, channels,
                        SAMPLE_RATE, nowUs()));
                chunks++;
                totalFrames += frames;
                int chunkPeak = 0;
                for (int i = 0; i < sampleCount; i++) {
                    int v = Math.abs((int) copy[i]);
                    if (v > chunkPeak) chunkPeak = v;
                }
                if (chunks <= 20 || (chunks % 500) == 0) {
                    logger.log(AppLogger.DEBUG, "audio", String.format(Locale.US,
                            "capture chunk=%d frames=%d total_frames=%d channels=%d peak=%d muted=%s",
                            chunks, frames, totalFrames, channels, chunkPeak,
                            localAudioMuted));
                }
            } else if (n < 0) {
                if (capturing) {
                    logger.log(AppLogger.WARN, "audio", "AudioRecord read error=" + n);
                    commands.add(new int[]{9, 0});
                }
                break;
            }
        }
    }

    private boolean ensureMediaProjection() {
        if (mediaProjection != null) return true;
        if (projectionStopped) {
            logger.log(AppLogger.WARN, "audio",
                    "media projection stopped; restart engine to capture again");
            return false;
        }
        if (projectionData == null) {
            logger.log(AppLogger.ERROR, "audio",
                    "missing media projection consent; start engine from app");
            return false;
        }
        try {
            MediaProjectionManager manager = (MediaProjectionManager)
                    context.getSystemService(Context.MEDIA_PROJECTION_SERVICE);
            if (manager == null) {
                logger.log(AppLogger.ERROR, "audio",
                        "MediaProjectionManager unavailable");
                return false;
            }
            mediaProjection = manager.getMediaProjection(
                    projectionResultCode, projectionData);
            if (mediaProjection == null) {
                logger.log(AppLogger.ERROR, "audio",
                        "media projection unavailable (consent denied or expired)");
                return false;
            }
            mediaProjection.registerCallback(new MediaProjection.Callback() {
                @Override
                public void onStop() {
                    if (projectionStopped) return;
                    projectionStopped = true;
                    logger.log(AppLogger.WARN, "audio",
                            "media projection stopped by system/user");
                    commands.add(new int[]{9, 0});
                }
            }, new Handler(Looper.getMainLooper()));
            logger.log(AppLogger.INFO, "audio",
                    "media projection active; app media capture ready");
            return true;
        } catch (Throwable t) {
            logger.log(AppLogger.ERROR, "audio",
                    "media projection setup failed: " + t);
            return false;
        }
    }

    private void releaseMediaProjection() {
        projectionStopped = true;
        MediaProjection projection = mediaProjection;
        mediaProjection = null;
        if (projection != null) {
            try {
                projection.stop();
            } catch (Throwable ignored) {
            }
        }
    }

    private void muteLocalMediaPlayback() {
        if (localAudioMuted) return;
        try {
            AudioManager am = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
            if (am == null) {
                logger.log(AppLogger.WARN, "audio",
                        "AudioManager unavailable; cannot mute local playback");
                return;
            }
            savedMusicVolume = am.getStreamVolume(AudioManager.STREAM_MUSIC);
            am.adjustStreamVolume(AudioManager.STREAM_MUSIC,
                    AudioManager.ADJUST_MUTE, 0);
            localAudioMuted = true;
            logger.log(AppLogger.INFO, "audio",
                    "muted STREAM_MUSIC for app media routing (saved="
                            + savedMusicVolume + ")");
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "audio",
                    "local playback mute failed: " + t);
        }
    }

    private void unmuteLocalMediaPlayback() {
        if (!localAudioMuted) return;
        try {
            AudioManager am = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
            if (am != null) {
                am.adjustStreamVolume(AudioManager.STREAM_MUSIC,
                        AudioManager.ADJUST_UNMUTE, 0);
                if (savedMusicVolume >= 0) {
                    int min = Build.VERSION.SDK_INT >= 28
                            ? am.getStreamMinVolume(AudioManager.STREAM_MUSIC) : 0;
                    int max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
                    int target = Math.max(min, Math.min(max, savedMusicVolume));
                    if (am.getStreamVolume(AudioManager.STREAM_MUSIC) != target) {
                        am.setStreamVolume(AudioManager.STREAM_MUSIC, target, 0);
                    }
                }
            }
            logger.log(AppLogger.INFO, "audio",
                    "restored STREAM_MUSIC after app media routing");
        } catch (Throwable t) {
            logger.log(AppLogger.WARN, "audio",
                    "local playback unmute failed: " + t);
        } finally {
            localAudioMuted = false;
            savedMusicVolume = -1;
        }
    }

    private void stopCapture() {
        capturing = false;
        AudioRecord record = audioRecord;
        if (record != null) {
            try {
                record.stop();
            } catch (Throwable ignored) {
            }
        }
        Thread t = captureThread;
        captureThread = null;
        if (t != null && t != Thread.currentThread()) {
            try {
                t.join(1000);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
        }
        if (record != null) {
            try {
                record.release();
            } catch (Throwable ignored) {
            }
            logger.log(AppLogger.INFO, "audio", "capture stopped");
        }
        if (audioRecord == record) audioRecord = null;
        if (captureIsAppAudio) {
            unmuteLocalMediaPlayback();
            captureIsAppAudio = false;
        }
        captureQueue.clear();
    }

    private void drainCapture() {
        PcmChunk chunk;
        while ((chunk = captureQueue.poll()) != null) {
            if (nativeHandle != 0) {
                NativeCore.onCapturePcm(nativeHandle, chunk.samples, chunk.frames,
                        chunk.channels, chunk.rate, chunk.timestampUs);
            }
        }
    }

    private void cleanup() {
        stopCapture();
        releaseMediaProjection();
        stopPlaybackThread();
        if (nativeHandle != 0) {
            try {
                NativeCore.down(nativeHandle);
                NativeCore.tick(nativeHandle, nowUs() + 1);
            } catch (Throwable ignored) {
            }
            NativeCore.destroy(nativeHandle);
            nativeHandle = 0;
        }
        releaseAudioTrack();
        if (a2dpProxy != null) {
            BluetoothManager bm = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
            BluetoothAdapter adapter = bm == null ? null : bm.getAdapter();
            if (adapter != null) {
                try {
                    adapter.closeProfileProxy(BluetoothProfile.A2DP, a2dpProxy);
                } catch (Throwable ignored) {
                }
            }
            a2dpProxy = null;
        }
        if (multicastLock != null) {
            try {
                if (multicastLock.isHeld()) {
                    multicastLock.release();
                }
            } catch (Throwable ignored) {
            }
            multicastLock = null;
        }
        audioThreadsRunning = false;
        if (audioServer != null) {
            try {
                audioServer.close();
            } catch (IOException ignored) {
            }
            audioServer = null;
        }
        Socket sender = audioSenderSocket;
        if (sender != null) {
            try {
                sender.close();
            } catch (IOException ignored) {
            }
            audioSenderSocket = null;
        }
        audioOutgoing.clear();
        audioIncoming.clear();
        if (controlSocket != null) {
            controlSocket.close();
            controlSocket = null;
        }
        logger.log(AppLogger.INFO, "main", "engine stopped");
        running = false;
    }

    public static String stateName(int state) {
        switch (state) {
            case 0: return "DOWN";
            case 1: return "STARTING";
            case 2: return "UP";
            case 3: return "DEGRADED";
            case 4: return "MIGRATING";
            case 5: return "DRAINING";
            case 6: return "FAILED";
            default: return "UNKNOWN(" + state + ")";
        }
    }

    public static String roleName(int role) {
        switch (role) {
            case 0: return "NONE";
            case 1: return "CANDIDATE";
            case 2: return "GATEWAY";
            default: return "UNKNOWN(" + role + ")";
        }
    }

    public static byte[] utf8(String s) {
        return s.getBytes(StandardCharsets.UTF_8);
    }
}
