package com.loomgit.eclipse.ui;

import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.*;
import com.google.gson.*;
import org.eclipse.core.resources.IFile;
import org.eclipse.jface.action.*;
import org.eclipse.jface.text.ITextSelection;
import org.eclipse.jface.viewers.*;
import org.eclipse.swt.widgets.Display;
import org.eclipse.ui.*;
import org.eclipse.ui.texteditor.ITextEditor;

final class EditorBlame implements IPartListener2, ISelectionChangedListener {
    private static final ScheduledExecutorService worker = Executors.newSingleThreadScheduledExecutor(task -> {
        Thread thread = new Thread(task, "LoomGit editor blame");
        thread.setDaemon(true);
        return thread;
    });
    private static final Map<IWorkbenchWindow, EditorBlame> windows = new HashMap<>();
    private static final IWindowListener listener = new IWindowListener() {
        @Override public void windowActivated(IWorkbenchWindow window) { windowOpened(window); }
        @Override public void windowDeactivated(IWorkbenchWindow window) {}
        @Override public void windowOpened(IWorkbenchWindow window) {
            windows.computeIfAbsent(window, EditorBlame::new);
        }
        @Override public void windowClosed(IWorkbenchWindow window) {
            EditorBlame observer = windows.remove(window);
            if (observer != null) {
                window.getPartService().removePartListener(observer);
                observer.attach(null);
            }
        }
    };
    private static boolean listening;
    static void start() {
        if (!PlatformUI.isWorkbenchRunning()) return;
        IWorkbench workbench = PlatformUI.getWorkbench();
        workbench.getDisplay().asyncExec(() -> {
            if (worker.isShutdown() || listening) return;
            listening = true;
            workbench.addWindowListener(listener);
            for (IWorkbenchWindow window : workbench.getWorkbenchWindows()) listener.windowOpened(window);
        });
    }
    static void stop() {
        worker.shutdownNow();
        if (!PlatformUI.isWorkbenchRunning()) return;
        IWorkbench workbench = PlatformUI.getWorkbench();
        Display display = workbench.getDisplay();
        if (!display.isDisposed()) display.asyncExec(() -> {
            workbench.removeWindowListener(listener);
            for (IWorkbenchWindow window : workbench.getWorkbenchWindows()) listener.windowClosed(window);
            windows.clear();
        });
    }
    private final Display display;
    private ITextEditor editor;
    private ISelectionProvider provider;
    private IStatusLineManager manager;
    private StatusLineContributionItem status;
    private ScheduledFuture<?> request;
    private int generation;

    private EditorBlame(IWorkbenchWindow window) {
        display = window.getShell().getDisplay();
        window.getPartService().addPartListener(this);
        attach(window.getPartService().getActivePart());
    }
    @Override public void partActivated(IWorkbenchPartReference ref) { attach(ref.getPart(false)); }
    @Override public void partClosed(IWorkbenchPartReference ref) {
        if (editor != null && editor == ref.getPart(false)) attach(null);
    }
    @Override public void partInputChanged(IWorkbenchPartReference ref) {
        if (editor != null && editor == ref.getPart(false)) attach(editor);
    }
    private void attach(IWorkbenchPart part) {
        generation++;
        if (request != null) request.cancel(false);
        if (provider instanceof IPostSelectionProvider)
            ((IPostSelectionProvider)provider).removePostSelectionChangedListener(this);
        if (provider != null) provider.removeSelectionChangedListener(this);
        if (status != null) {
            manager.remove(status);
            status.dispose();
            manager.update(false);
            status = null;
        }
        editor = part instanceof ITextEditor ? (ITextEditor)part : null;
        provider = editor == null ? null : editor.getSelectionProvider();
        if (provider == null) return;
        if (provider instanceof IPostSelectionProvider)
            ((IPostSelectionProvider)provider).addPostSelectionChangedListener(this);
        provider.addSelectionChangedListener(this);
        schedule(provider.getSelection());
    }
    @Override public void selectionChanged(SelectionChangedEvent event) { schedule(event.getSelection()); }
    private void schedule(ISelection selection) {
        int token = ++generation;
        if (request != null) request.cancel(false);
        if (!(selection instanceof ITextSelection) || worker.isShutdown()) return;
        IFile file = EditorHandler.source(editor);
        int line = ((ITextSelection)selection).getStartLine() + 1;
        if (file == null || line < 1) return;
        boolean dirty = editor.isDirty();
        request = worker.schedule(() -> {
            if (dirty) {
                update(token, "LoomGit  未保存，保存后查看归属");
                return;
            }
            EditorHandler.query(file, "repository.blame", line).thenApply(response -> {
                JsonObject row = response.getAsJsonObject().getAsJsonArray("lines").get(0).getAsJsonObject();
                if (row.get("uncommitted").getAsBoolean()) return "LoomGit  未提交";
                return "LoomGit  " + row.get("shortHash").getAsString() + "  " + row.get("author").getAsString()
                    + "  " + row.get("summary").getAsString();
            }).whenComplete((message, failure) -> update(token, message));
        }, 120, TimeUnit.MILLISECONDS);
    }
    private void update(int token, String message) {
        if (display.isDisposed()) return;
        display.asyncExec(() -> {
            if (generation != token || editor == null || worker.isShutdown()) return;
            if (status == null && message == null) return;
            if (status == null) {
                manager = editor.getEditorSite().getActionBars().getStatusLineManager();
                status = new StatusLineContributionItem("com.loomgit.eclipse.blame", 42);
                manager.add(status);
            }
            status.setText(message == null ? "" : message);
            manager.update(false);
        });
    }
}
