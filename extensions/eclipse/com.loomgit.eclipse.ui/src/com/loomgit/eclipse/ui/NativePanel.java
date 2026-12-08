package com.loomgit.eclipse.ui;

import java.nio.file.Path;
import java.util.concurrent.*;
import com.google.gson.*;
import com.loomgit.eclipse.core.*;
import org.eclipse.swt.SWT;
import org.eclipse.swt.layout.*;
import org.eclipse.swt.widgets.*;

final class NativePanel {
    private final Path repo;
    private final Composite pane;
    private final Display display;
    private final org.eclipse.swt.widgets.List files;
    private final Text message;
    private final Label status;
    private final Button stage, unstage, commit, undo;
    private NativeClient client;
    private JsonObject snapshot;
    private boolean busy;
    NativePanel(Composite parent, Path repo, Runnable retry) {
        this.repo = repo;
        pane = new Composite(parent, SWT.NONE); pane.setLayout(new GridLayout(3, false)); display = pane.getDisplay();
        Button runtime = button("选择本地 WebView2 Runtime 并切换到图形工作台", () -> chooseRuntime(retry));
        runtime.setLayoutData(new GridData(SWT.FILL, SWT.CENTER, true, false, 3, 1));
        status = new Label(pane, SWT.WRAP); status.setText("Opening " + repo);
        status.setLayoutData(new GridData(SWT.FILL, SWT.CENTER, true, false, 3, 1));
        files = new org.eclipse.swt.widgets.List(pane, SWT.BORDER | SWT.V_SCROLL | SWT.SINGLE);
        files.setLayoutData(new GridData(SWT.FILL, SWT.FILL, true, true, 3, 1));
        stage = button("Stage", () -> change("stage"));
        unstage = button("Unstage", () -> change("unstage"));
        undo = button("撤销上一步操作", this::undo);
        message = new Text(pane, SWT.BORDER | SWT.MULTI | SWT.WRAP | SWT.V_SCROLL);
        message.setMessage("Commit message"); message.setTextLimit(16000);
        GridData gd = new GridData(SWT.FILL, SWT.FILL, true, false, 3, 1); gd.heightHint = 65; message.setLayoutData(gd);
        commit = button("Commit staged", this::commit);
        buttons(false);
        CompletableFuture.supplyAsync(() -> {
            try { return new NativeClient(frame -> {
                String method = frame.get("method").getAsString();
                display.asyncExec(() -> {
                    if (pane.isDisposed() || client == null) return;
                    if (method.equals("repository.changed")) { CorePlugin.get().refresh(repo); if (!busy) refresh(); }
                    else if (method.equals("auth.prompt")) ProjectSessions.prompt(client, frame.getAsJsonObject("params"));
                });
            }); } catch (Exception e) { throw new CompletionException(e); }
        }).whenComplete((connection, err) -> display.asyncExec(() -> {
            if (pane.isDisposed()) { if (connection != null) connection.close(); return; }
            if (err != null) { error(err); return; }
            client = connection;
            show(client.call("initialize", new JsonObject()).thenCompose(ignore -> client.call("repository.open", ProjectSessions.params(repo))));
        }));
        pane.addListener(SWT.Dispose, e -> { if (client != null) CompletableFuture.runAsync(client::close); });
    }
    private void chooseRuntime(Runnable retry) {
        DirectoryDialog dialog = new DirectoryDialog(pane.getShell());
        dialog.setMessage("选择包含 msedgewebview2.exe 的 WebView2 Fixed Runtime 目录");
        String path = dialog.open();
        if (path == null) return;
        if (!Preferences.validRuntime(path)) {
            status.setText("目录中找不到 msedgewebview2.exe，请选择解压后的 Fixed Runtime 目录。");
            pane.layout();
            return;
        }
        UIPlugin.get().getPreferenceStore().setValue("edgeDir", path);
        UIPlugin.get().getPreferenceStore().setValue("native", false);
        retry.run();
    }
    private void undo() {
        show(client.call("oplog.undo", ProjectSessions.params(repo))
            .thenCompose(ignore -> client.call("repository.snapshot", ProjectSessions.params(repo))));
    }
    private Button button(String label, Runnable action) {
        Button b = new Button(pane, SWT.PUSH); b.setText(label); b.addListener(SWT.Selection, e -> action.run()); return b;
    }
    private void buttons(boolean enable) { stage.setEnabled(enable); unstage.setEnabled(enable); commit.setEnabled(enable); undo.setEnabled(enable); }
    private void error(Throwable e) { Throwable cause = e.getCause() == null ? e : e.getCause(); status.setText(cause.getMessage()); pane.layout(); }
    private void refresh() { show(client.call("repository.snapshot", ProjectSessions.params(repo))); }
    private void show(CompletableFuture<JsonElement> result) {
        busy = true; buttons(false);
        result.whenComplete((value, err) -> display.asyncExec(() -> {
            if (pane.isDisposed()) return;
            busy = false; buttons(snapshot != null || err == null);
            if (err != null) { error(err); return; }
            snapshot = value.getAsJsonObject();
            ProjectSessions.setStatus(repo, snapshot);
            files.removeAll();
            for (JsonElement entry : snapshot.getAsJsonArray("files")) {
                JsonObject f = entry.getAsJsonObject();
                files.add(f.get("index").getAsString() + f.get("workingDir").getAsString() + "  " + f.get("path").getAsString());
            }
            status.setText(repo + "  /  " + snapshot.get("currentBranch").getAsString()); pane.layout();
        }));
    }
    private void change(String action) {
        int selected = files.getSelectionIndex(); if (selected < 0 || snapshot == null) return;
        JsonObject params = ProjectSessions.params(repo);
        params.add("expected", snapshot); params.addProperty("action", action);
        params.add("file", snapshot.getAsJsonArray("files").get(selected).getAsJsonObject().get("path"));
        show(client.call("repository.changeIndex", params).thenCompose(ignore -> client.call("repository.snapshot", ProjectSessions.params(repo))));
    }
    private void commit() {
        if (message.getText().isBlank()) { status.setText("Enter a commit message"); return; }
        JsonObject options = new JsonObject(); options.addProperty("message", message.getText().replace("\r\n", "\n")); options.addProperty("stagedOnly", true);
        JsonObject step = new JsonObject(); step.addProperty("operation", "commit"); step.add("params", options);
        JsonArray steps = new JsonArray(); steps.add(step);
        JsonObject params = ProjectSessions.params(repo); params.add("steps", steps); params.add("expected", snapshot);
        show(client.call("plan.execute", params).thenCompose(result -> {
            if (result.isJsonObject() && result.getAsJsonObject().has("ok") && !result.getAsJsonObject().get("ok").getAsBoolean())
                throw new CompletionException(new IllegalStateException(result.getAsJsonObject().get("message").getAsString()));
            display.asyncExec(() -> { if (!pane.isDisposed()) message.setText(""); });
            return client.call("repository.snapshot", ProjectSessions.params(repo));
        }));
    }
}
