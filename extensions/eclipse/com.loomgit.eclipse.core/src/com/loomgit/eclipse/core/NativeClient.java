package com.loomgit.eclipse.core;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.URI;
import java.net.http.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.time.Duration;
import java.util.Arrays;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;
import javax.crypto.Cipher;
import javax.crypto.spec.*;
import com.google.gson.*;

public final class NativeClient implements AutoCloseable, WebSocket.Listener {
    private final ExecutorService sender = Executors.newSingleThreadExecutor(task -> {
        Thread thread = new Thread(task, "LoomGit RPC sender");
        thread.setDaemon(true);
        return thread;
    });
    private final SecureRandom random = new SecureRandom();
    private final AtomicLong sequence = new AtomicLong();
    private final ConcurrentMap<Long, CompletableFuture<JsonElement>> pending = new ConcurrentHashMap<>();
    private final ByteArrayOutputStream fragment = new ByteArrayOutputStream();
    private final Consumer<JsonObject> notification;
    private final SecretKeySpec key;
    private final Daemon process;
    private final WebSocket socket;
    private static final String ORIGIN = "http://127.0.0.1:1";

    public NativeClient(Consumer<JsonObject> notification) throws Exception {
        this.notification = notification;
        process = Daemon.start(ORIGIN);
        try {
            JsonObject handshake = process.handshake;
            String hex = handshake.get("key").getAsString();
            byte[] secret = new byte[32];
            for (int i = 0; i < secret.length; i++) secret[i] = (byte) Integer.parseInt(hex.substring(i * 2, i * 2 + 2), 16);
            key = new SecretKeySpec(secret, "AES");
            socket = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(8)).build().newWebSocketBuilder()
                .header("Origin", ORIGIN).subprotocols("loomgit." + handshake.get("token").getAsString())
                .buildAsync(URI.create("ws://127.0.0.1:" + handshake.get("port").getAsInt() + "/rpc"), this)
                .get(10, TimeUnit.SECONDS);
            process.connected();
        } catch (Exception e) { process.close(); throw e; }
    }
    public CompletableFuture<JsonElement> call(String method, JsonObject params) {
        long id = sequence.incrementAndGet();
        CompletableFuture<JsonElement> result = new CompletableFuture<>();
        pending.put(id, result);
        result.orTimeout(60, TimeUnit.SECONDS).whenComplete((v, e) -> pending.remove(id));
        try {
            sender.execute(() -> send(id, method, params, result));
        } catch (RejectedExecutionException closed) {
            result.completeExceptionally(closed);
        }
        return result;
    }
    private void send(long id, String method, JsonObject params, CompletableFuture<JsonElement> result) {
        if (result.isDone()) return;
        JsonObject frame = new JsonObject();
        frame.addProperty("jsonrpc", "2.0");
        frame.addProperty("id", id);
        frame.addProperty("method", method);
        frame.add("params", params);
        try {
            byte[] iv = new byte[12];
            random.nextBytes(iv);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key, new GCMParameterSpec(128, iv));
            byte[] data = cipher.doFinal(frame.toString().getBytes(StandardCharsets.UTF_8));
            socket.sendBinary(ByteBuffer.allocate(12 + data.length).put(iv).put(data).flip(), true).join();
        } catch (Exception e) { result.completeExceptionally(e); }
    }
    @Override public void onOpen(WebSocket ws) { ws.request(1); }
    @Override public CompletionStage<?> onBinary(WebSocket ws, ByteBuffer bytes, boolean last) {
        try {
            if ((long) fragment.size() + bytes.remaining() > 16 * 1024 * 1024) throw new IOException("RPC frame too large");
            byte[] chunk = new byte[bytes.remaining()];
            bytes.get(chunk);
            fragment.write(chunk);
            if (last) {
                byte[] packet = fragment.toByteArray();
                fragment.reset();
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, Arrays.copyOf(packet, 12)));
                String text = new String(cipher.doFinal(packet, 12, packet.length - 12), StandardCharsets.UTF_8);
                JsonObject frame = JsonParser.parseString(text).getAsJsonObject();
                if (frame.has("method")) notification.accept(frame);
                else {
                    CompletableFuture<JsonElement> result = pending.remove(frame.get("id").getAsLong());
                    if (result != null && frame.has("error")) result.completeExceptionally(new IOException(frame.getAsJsonObject("error").get("message").getAsString()));
                    else if (result != null) result.complete(frame.get("result"));
                }
            }
            ws.request(1);
        } catch (Exception e) { onError(ws, e); ws.abort(); }
        return null;
    }
    @Override public void onError(WebSocket ws, Throwable e) {
        for (CompletableFuture<JsonElement> result : pending.values()) result.completeExceptionally(e);
    }
    @Override public CompletionStage<?> onClose(WebSocket ws, int status, String reason) {
        onError(ws, new IOException("LoomGit disconnected (" + status + ")"));
        return null;
    }
    @Override public void close() { sender.shutdownNow(); socket.abort(); process.close(); onError(socket, new IOException("Session closed")); }
}
