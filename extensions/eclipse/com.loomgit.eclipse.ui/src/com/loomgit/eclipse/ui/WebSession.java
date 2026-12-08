package com.loomgit.eclipse.ui;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.Consumer;
import com.google.gson.*;
import com.loomgit.eclipse.core.*;

// Only packaged static resources and authenticated workbench events are served here.
final class WebSession implements AutoCloseable {
    final ServerSocket listener;
    final String origin;
    final Daemon daemon;
    private final Thread acceptor;
    private final ExecutorService clients;
    private final Consumer<JsonObject> event;

    WebSession(Consumer<JsonObject> event) throws Exception {
        this.event = event;
        listener = new ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"));
        origin = "http://127.0.0.1:" + listener.getLocalPort();
        try { daemon = Daemon.start(origin); }
        catch (Exception e) { listener.close(); throw e; }
        clients = new ThreadPoolExecutor(2, 4, 15, TimeUnit.SECONDS, new ArrayBlockingQueue<>(16), task -> {
            Thread t = new Thread(task, "LoomGit local HTTP"); t.setDaemon(true); return t;
        });
        acceptor = new Thread(this::accept, "LoomGit loopback assets");
        acceptor.setDaemon(true);
        acceptor.start();
    }
    String url(Path repo, boolean dark, JsonObject history) {
        JsonObject h = daemon.handshake;
        return origin + "/index.html#port=" + h.get("port").getAsInt() + "&token=" + h.get("token").getAsString()
            + "&key=" + h.get("key").getAsString() + "&repoPath=" + URLEncoder.encode(repo.toString(), StandardCharsets.UTF_8)
            + "&theme=" + (dark ? "dark" : "light")
            + (history == null ? "" : "&history=" + URLEncoder.encode(history.toString(), StandardCharsets.UTF_8));
    }
    private void accept() {
        while (!listener.isClosed()) try {
            Socket socket = listener.accept();
            try { clients.execute(() -> serve(socket)); } catch (RejectedExecutionException e) { socket.close(); }
        } catch (IOException e) { if (!listener.isClosed()) CorePlugin.log(e); }
    }
    private void serve(Socket socket) {
        try (Socket connection = socket) {
            connection.setSoTimeout(4000);
            InputStream input = new BufferedInputStream(connection.getInputStream());
            ByteArrayOutputStream head = new ByteArrayOutputStream();
            int end = 0;
            while (end != 0x0d0a0d0a && head.size() < 16384) {
                int b = input.read();
                if (b < 0) return;
                head.write(b); end = (end << 8) | b;
            }
            if (end != 0x0d0a0d0a) return;
            String[] lines = head.toString(StandardCharsets.US_ASCII).split("\r\n");
            String[] request = lines[0].split(" ");
            Map<String, String> headers = new HashMap<>();
            for (int i = 1; i < lines.length; i++) {
                int colon = lines[i].indexOf(':');
                if (colon <= 0 || headers.put(lines[i].substring(0, colon).toLowerCase(Locale.ROOT), lines[i].substring(colon + 1).trim()) != null) return;
            }
            OutputStream out = connection.getOutputStream();
            if (request.length != 3 || !origin.substring(7).equals(headers.get("host"))) { reply(out, 403, "", new byte[0]); return; }
            String path = request[1];
            if (request[0].equals("POST") && path.equals("/host/event")) {
                String expected = "Bearer " + daemon.handshake.get("token").getAsString();
                String received = headers.getOrDefault("authorization", "");
                if (!origin.equals(headers.get("origin")) || !MessageDigest.isEqual(expected.getBytes(StandardCharsets.UTF_8), received.getBytes(StandardCharsets.UTF_8))) {
                    reply(out, 403, "", new byte[0]); return;
                }
                int size = Integer.parseInt(headers.getOrDefault("content-length", "0"));
                if (size < 1 || size > 1024 * 1024) { reply(out, 413, "", new byte[0]); return; }
                byte[] data = input.readNBytes(size);
                if (data.length != size) return;
                JsonObject frame = JsonParser.parseString(new String(data, StandardCharsets.UTF_8)).getAsJsonObject();
                String method = frame.get("method").getAsString();
                if (method.equals("host.status") || method.equals("repository.changed")) daemon.connected();
                event.accept(frame);
                reply(out, 204, "", new byte[0]);
                return;
            }
            if (request[0].equals("GET") && (path.equals("/index.html") || path.matches("/assets/[A-Za-z0-9_./-]+")) && !path.contains("..")) {
                URL asset = UIPlugin.get().getBundle().getEntry("web" + path);
                if (asset != null) try (InputStream resource = asset.openStream()) {
                    String mime = path.endsWith(".js") ? "application/javascript" : path.endsWith(".css") ? "text/css" :
                        path.endsWith(".html") ? "text/html; charset=utf-8" : "application/octet-stream";
                    reply(out, 200, mime, resource.readAllBytes());
                    return;
                }
            }
            reply(out, 404, "", new byte[0]);
        } catch (IOException | RuntimeException e) { if (!listener.isClosed() && !(e instanceof SocketException)) CorePlugin.log(e); }
    }
    private void reply(OutputStream out, int code, String type, byte[] body) throws IOException {
        String csp = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws://127.0.0.1:"
            + daemon.handshake.get("port").getAsInt() + "; img-src 'self' data:; object-src 'none'; frame-ancestors 'none'; base-uri 'none'";
        String headers = "HTTP/1.1 " + code + " Response\r\nConnection: close\r\nContent-Length: " + body.length
            + "\r\nContent-Type: " + (type.isEmpty() ? "text/plain" : type) + "\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer"
            + "\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: " + csp + "\r\n\r\n";
        out.write(headers.getBytes(StandardCharsets.US_ASCII)); out.write(body); out.flush();
    }
    @Override public void close() {
        try { listener.close(); } catch (IOException e) { CorePlugin.log(e); }
        clients.shutdownNow();
        daemon.close();
    }
}
