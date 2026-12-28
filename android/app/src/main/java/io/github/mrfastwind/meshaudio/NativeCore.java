package io.github.mrfastwind.meshaudio;

public final class NativeCore {
    static {
        System.loadLibrary("mesh_audio_android");
    }

    public interface Callbacks {
        void onSendPacket(byte[] packet, int family, int port, byte[] addr);
        void onBtConnect(byte[] endpoint);
        void onBtDisconnect();
        void onWritePcm(short[] samples, int frames, int channels, int sampleRate);
        void onStateChanged(int state, int role, int epoch);
        void onAudioRouteChanged(int state, int role, int gatewayId, int epoch, int mode);
        void onPlayerCommand(int command);
        void onLog(int level, String component, String message);
    }

    public static native long create(
            int deviceId, int controlPort, int audioPort, boolean btCapable,
            byte[] btEndpoint, int heartbeatMs, int peerTimeoutMs,
            int switchMarginPct, int dwellMs, int cooldownMs, Callbacks callbacks);

    public static native void destroy(long ctx);
    public static native int up(long ctx);
    public static native int down(long ctx);
    public static native int tick(long ctx, long nowUs);

    public static native int recvPacket(
            long ctx, byte[] packet, int len, byte[] addr16,
            int family, int port, long nowUs);

    public static native int onBtLink(
            long ctx, boolean connected, byte[] endpoint,
            int rssiDbm, int qualityPct, long nowUs);

    public static native int onEndpointChanged(
            long ctx, byte[] endpoint, long nowUs);

    public static native int onLocation(
            long ctx, int xCm, int yCm, int zCm, int ageMs, long nowUs);

    public static native int onSignal(
            long ctx, int peerId, int rssiDbm, int qualityPct, long nowUs);

    public static native int onCapturePcm(
            long ctx, short[] samples, int frames, int channels,
            int sampleRate, long timestampUs);

    public static native int[] getSnapshot(long ctx);
    public static native int[] getPeers(long ctx);
    public static native int addPairedDevice(long ctx, int deviceId);
    public static native int setLocalName(long ctx, String name);
    public static native int setBtDeviceInfo(long ctx, byte[] endpoint, String name);
    public static native String[] getPeerNames(long ctx);
    public static native int discover(long ctx, long nowUs);
    public static native int takeLeader(long ctx, long nowUs);
    public static native int setAudioRouting(long ctx, boolean enabled, long nowUs);
    public static native int setAudioRoutingMode(long ctx, int mode, long nowUs);
    public static native int audioRoutingEnabled(long ctx);
    public static native int audioRoutingMode(long ctx);
    public static native int sendPlayerCommand(long ctx, int command, long nowUs);
    public static native int requestPromote(long ctx, int deviceId, long nowUs);
    public static native int acceptDevice(long ctx, int deviceId, long nowUs);
    public static native int rejectDevice(long ctx, int deviceId, long nowUs);
    public static native int unpairDevice(long ctx, int deviceId, long nowUs);

    private NativeCore() {
    }
}
