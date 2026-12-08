package com.loomgit.eclipse.ui;

import java.io.IOException;
import java.nio.file.Path;
import java.util.*;
import java.util.concurrent.*;
import com.google.gson.*;
import com.loomgit.eclipse.core.*;
import org.eclipse.core.resources.*;
import org.eclipse.jface.dialogs.InputDialog;
import org.eclipse.jface.window.Window;
import org.eclipse.swt.SWT;
import org.eclipse.swt.widgets.*;
import org.eclipse.ui.*;

public final class ProjectSessions implements IStartup {
    private static final Map<Path, CompletableFuture<NativeClient>> projects = new HashMap<>();
    private static boolean stopped;
    private static final IResourceChangeListener changes = event -> {
        IResourceDelta root = event.getDelta();
        if (root == null) return;
        for (IResourceDelta delta : root.getAffectedChildren()) {
            if (delta.getKind() != IResourceDelta.CHANGED || (delta.getFlags() & IResourceDelta.OPEN) != 0) {
                CompletableFuture.runAsync(ProjectSessions::discover);
                break;
            }
        }
    };
    @Override public void earlyStartup() {
        ResourcesPlugin.getWorkspace().addResourceChangeListener(changes, IResourceChangeEvent.POST_CHANGE);
        EditorBlame.start();
        discover();
    }
    private static void discover() {
        Set<Path> open = new HashSet<>();
        for (IProject p : ResourcesPlugin.getWorkspace().getRoot().getProjects()) {
            if (!p.isAccessible() || p.getLocation() == null) continue;
            Path repo = CorePlugin.repository(p.getLocation().toFile().toPath());
            if (repo != null) open.add(repo);
        }
        synchronized (projects) {
            if (stopped) return;
            for (Path repo : open) if (!projects.containsKey(repo)) {
                CompletableFuture<NativeClient> client = CompletableFuture.supplyAsync(() -> {
                    try {
                        NativeClient connected = new NativeClient(frame -> handle(repo, frame));
                        try {
                            connected.call("initialize", new JsonObject()).join();
                            setStatus(repo, connected.call("repository.open", params(repo)).join().getAsJsonObject());
                        } catch (RuntimeException e) { connected.close(); throw e; }
                        return connected;
                    } catch (Exception e) { throw new CompletionException(e); }
                });
                projects.put(repo, client);
                client.whenComplete((v, e) -> {
                    if (e != null) { synchronized (projects) { projects.remove(repo, client); } CorePlugin.log(e); }
                });
            }
            projects.entrySet().removeIf(entry -> {
                if (open.contains(entry.getKey())) return false;
                entry.getValue().thenAccept(NativeClient::close);
                return true;
            });
        }
    }
    static CompletableFuture<NativeClient> client(Path repo) {
        synchronized (projects) {
            CompletableFuture<NativeClient> existing = projects.get(repo);
            if (existing != null) return existing;
        }
        discover();
        synchronized (projects) {
            CompletableFuture<NativeClient> client = projects.get(repo);
            if (client != null) return client;
        }
        return CompletableFuture.failedFuture(new IOException("Open an Eclipse project in " + repo));
    }
    static JsonObject params(Path repo) {
        JsonObject p = new JsonObject(); p.addProperty("repoPath", repo.toString()); return p;
    }
    static void setStatus(Path repo, JsonObject snapshot) {
        Set<Path> dirty = new HashSet<>();
        for (JsonElement file : snapshot.getAsJsonArray("files")) dirty.add(repo.resolve(file.getAsJsonObject().get("path").getAsString()).normalize());
        CorePlugin.get().status(repo, dirty); Decorator.update();
    }
    private static void handle(Path repo, JsonObject frame) {
        String method = frame.get("method").getAsString();
        CompletableFuture<NativeClient> client;
        synchronized (projects) { client = projects.get(repo); }
        if (client == null) return;
        if (method.equals("repository.changed")) {
            CorePlugin.get().refresh(repo);
            client.thenCompose(c -> c.call("repository.snapshot", params(repo)))
                .thenAccept(s -> setStatus(repo, s.getAsJsonObject())).exceptionally(e -> { CorePlugin.log(e); return null; });
        } else if (method.equals("auth.prompt")) {
            client.thenAccept(c -> prompt(c, frame.getAsJsonObject("params")));
        }
    }
    static void prompt(NativeClient client, JsonObject params) {
        PlatformUI.getWorkbench().getDisplay().asyncExec(() -> {
            Shell shell = PlatformUI.getWorkbench().getActiveWorkbenchWindow().getShell();
            InputDialog prompt = new InputDialog(shell, "Git credentials", params.get("prompt").getAsString(), "", null) {
                @Override protected int getInputTextStyle() { return super.getInputTextStyle() | SWT.PASSWORD; }
            };
            JsonObject reply = new JsonObject();
            reply.add("requestId", params.get("requestId"));
            reply.add("value", prompt.open() == Window.OK ? new JsonPrimitive(prompt.getValue()) : JsonNull.INSTANCE);
            client.call("auth.reply", reply);
        });
    }
    static void stop() {
        EditorBlame.stop();
        ResourcesPlugin.getWorkspace().removeResourceChangeListener(changes);
        synchronized (projects) {
            stopped = true;
            projects.values().forEach(f -> f.thenAccept(NativeClient::close));
            projects.clear();
        }
    }
}
