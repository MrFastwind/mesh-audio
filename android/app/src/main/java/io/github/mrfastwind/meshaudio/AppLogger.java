package io.github.mrfastwind.meshaudio;

import android.content.Context;
import android.util.Log;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.time.Instant;
import java.time.ZoneOffset;
import java.time.format.DateTimeFormatter;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;

public final class AppLogger {
    public interface Listener {
        void onLogLine(String line);
    }

    public static final int ERROR = 0;
    public static final int WARN = 1;
    public static final int INFO = 2;
    public static final int DEBUG = 3;
    public static final int TRACE = 4;

    private static final long MAX_BYTES = 1024L * 1024L;
    private static final int BACKUPS = 3;
    private static final DateTimeFormatter TS =
            DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'")
                    .withZone(ZoneOffset.UTC);
    private static final String[] LEVEL_NAMES = {"ERROR", "WARN", "INFO", "DEBUG", "TRACE"};

    private static AppLogger instance;

    private final File logFile;
    private final Object lock = new Object();
    private final ArrayDeque<String> recent = new ArrayDeque<>();
    private final List<Listener> listeners = new CopyOnWriteArrayList<>();
    private int minLevel = 3; // DEBUG default

    private AppLogger(File logFile) {
        this.logFile = logFile;
    }

    public static synchronized AppLogger init(Context context) {
        if (instance == null) {
            File dir = context.getExternalFilesDir("logs");
            if (dir == null) {
                dir = new File(context.getFilesDir(), "logs");
            }
            //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
            instance = new AppLogger(new File(dir, "mesh-audio.log"));
        }
        return instance;
    }

    public static AppLogger get() {
        if (instance == null) {
            throw new IllegalStateException("AppLogger not initialized");
        }
        return instance;
    }

    public void setMinLevel(int level) {
        minLevel = Math.max(0, Math.min(4, level));
        synchronized (lock) {
            writeLine("INFO", "logger", "min level set to " + LEVEL_NAMES[minLevel]);
        }
    }

    public int getMinLevel() {
        return minLevel;
    }

    public File getLogFile() {
        return logFile;
    }

    public void addListener(Listener listener) {
        listeners.add(listener);
    }

    public void removeListener(Listener listener) {
        listeners.remove(listener);
    }

    public void log(int level, String component, String message) {
        if (level > minLevel) {
            return;
        }
        String name = level >= 0 && level < LEVEL_NAMES.length ? LEVEL_NAMES[level] : "INFO";
        synchronized (lock) {
            writeLine(name, component, message);
        }
    }

    private void writeLine(String level, String component, String message) {
        String line = TS.format(Instant.now()) + " " + level
                + " component=" + sanitize(component)
                + " msg=\"" + escape(message) + "\"";
        int priority = Log.DEBUG;
        switch (level) {
            case "ERROR": priority = Log.ERROR; break;
            case "WARN": priority = Log.WARN; break;
            case "INFO": priority = Log.INFO; break;
            case "DEBUG": priority = Log.DEBUG; break;
            case "TRACE": priority = Log.VERBOSE; break;
            default: break;
        }
        Log.println(priority, "MeshAudio", line);
        appendToFile(line);
        recent.addLast(line);
        while (recent.size() > 3000) {
            recent.removeFirst();
        }
        for (Listener listener : listeners) {
            listener.onLogLine(line);
        }
    }

    private void appendToFile(String line) {
        try {
            byte[] bytes = (line + "\n").getBytes(StandardCharsets.UTF_8);
            if (logFile.exists() && logFile.length() + bytes.length > MAX_BYTES) {
                rotate();
            }
            try (FileOutputStream out = new FileOutputStream(logFile, true)) {
                out.write(bytes);
                out.flush();
            }
        } catch (IOException e) {
            Log.e("MeshAudio", "failed writing log file", e);
        }
    }

    private void rotate() {
        for (int i = BACKUPS; i >= 1; i--) {
            File backup = new File(logFile.getPath() + "." + i);
            if (i == BACKUPS && backup.exists()) {
                //noinspection ResultOfMethodCallIgnored
                backup.delete();
            }
            if (i == 1) {
                if (logFile.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    logFile.renameTo(backup);
                }
            } else {
                File prev = new File(logFile.getPath() + "." + (i - 1));
                if (prev.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    prev.renameTo(backup);
                }
            }
        }
    }

    public String recentText(int maxLines) {
        synchronized (lock) {
            List<String> lines = new ArrayList<>(recent);
            int from = Math.max(0, lines.size() - maxLines);
            StringBuilder sb = new StringBuilder();
            for (int i = from; i < lines.size(); i++) {
                sb.append(lines.get(i)).append('\n');
            }
            return sb.toString();
        }
    }

    public void clear() {
        synchronized (lock) {
            recent.clear();
            //noinspection ResultOfMethodCallIgnored
            logFile.delete();
        }
    }

    private static String sanitize(String s) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.') {
                sb.append(c);
            } else {
                sb.append('_');
            }
        }
        return sb.toString();
    }

    private static String escape(String s) {
        return s.replace("\\", "\\\\")
                .replace("\"", "\\\"")
                .replace("\n", "\\n")
                .replace("\r", "\\r");
    }
}
