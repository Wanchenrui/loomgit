package com.loomgit.eclipse.core;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;
import com.google.gson.*;
import org.eclipse.core.runtime.*;

public final class Daemon implements AutoCloseable {
    private final Process process;
    private volatile boolean connected;
    public final JsonObject handshake;
    private Daemon(Process process, JsonObject handshake) {
        this.process = process;
        this.handshake = handshake;
        CorePlugin.get().opened(this);
    }
    public static Daemon start(String origin) throws Exception {
        String platform = Platform.getOS();
        String filename = platform.equals(Platform.OS_WIN32) ? "loomgit-daemon.exe" : "loomgit-daemon";
        File directory = FileLocator.getBundleFile(CorePlugin.get().getBundle());
        File executable = directory.toPath().resolve("bin").resolve(platform + "-" + Platform.getOSArch()).resolve(filename).toFile();
        if (!executable.isFile()) throw new IOException("Bundled daemon missing from installed LoomGit feature: " + executable);
        if (!executable.canExecute()) throw new IOException("Installed daemon lacks execute permission: " + executable);
        Process proc = new ProcessBuilder(executable.getPath(), "--websocket", "127.0.0.1:0", "--origin", origin)
            .redirectError(ProcessBuilder.Redirect.INHERIT).start();
        try {
            String line = CompletableFuture.supplyAsync(() -> {
                try { return new BufferedReader(new InputStreamReader(proc.getInputStream(), StandardCharsets.UTF_8)).readLine(); }
                catch (IOException e) { throw new CompletionException(e); }
            }).get(15, TimeUnit.SECONDS);
            if (line == null) throw new IOException("Daemon exited before handshake");
            JsonObject handshake = JsonParser.parseString(line).getAsJsonObject();
            int port = handshake.get("port").getAsInt();
            if (port < 1 || port > 65535 || !origin.equals(handshake.get("origin").getAsString())
                    || !handshake.get("token").getAsString().matches("[0-9a-f]{64}")
                    || !handshake.get("key").getAsString().matches("[0-9a-f]{64}"))
                throw new IOException("Invalid loopback handshake");
            return new Daemon(proc, handshake);
        } catch (Exception e) { proc.destroy(); throw e; }
    }
    public void connected() { connected = true; }
    @Override public void close() {
        try { process.getOutputStream().close(); } catch (IOException ignored) {}
        // A connected daemon drains pending Git transactions after the web socket closes.
        if (!connected) process.destroy();
        CorePlugin plugin = CorePlugin.get();
        if (plugin != null) plugin.closed(this);
    }
}
