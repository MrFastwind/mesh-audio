package io.github.mrfastwind.meshaudio;

import android.content.Context;
import android.os.Build;
import android.provider.Settings;

import java.net.InetAddress;
import java.nio.charset.StandardCharsets;

public final class DeviceIdentity {
    private DeviceIdentity() {
    }

    public static String hostname(Context context) {
        try {
            String value = Settings.Global.getString(context.getContentResolver(), "device_name");
            if (value != null && !value.trim().isEmpty()) {
                return value.trim();
            }
        } catch (Throwable ignored) {
        }
        try {
            String value = InetAddress.getLocalHost().getHostName();
            if (value != null && !value.trim().isEmpty()
                    && !"localhost".equalsIgnoreCase(value.trim())) {
                return value.trim();
            }
        } catch (Throwable ignored) {
        }
        if (Build.MODEL != null && !Build.MODEL.trim().isEmpty()) {
            return Build.MODEL.trim();
        }
        return "android";
    }

    public static int defaultId(Context context) {
        return idFromHostname(hostname(context));
    }

    public static int idFromHostname(String name) {
        int h = 0x811c9dc5;
        for (byte b : name.trim().getBytes(StandardCharsets.UTF_8)) {
            h ^= (b & 0xff);
            h *= 0x01000193;
        }
        int id = h & 0x7fffffff;
        return id == 0 ? 1 : id;
    }
}
