package com.loomgit.eclipse.ui;

import java.nio.file.Path;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;
import com.google.gson.*;
import com.loomgit.eclipse.core.*;
import org.eclipse.core.resources.*;
import org.eclipse.core.runtime.*;
import org.eclipse.jface.viewers.*;
import org.eclipse.swt.*;
import org.eclipse.swt.browser.*;
import org.eclipse.swt.layout.*;
import org.eclipse.swt.widgets.*;
import org.eclipse.ui.*;

final class WorkbenchPanel {
    private static final String initialRuntime = System.getProperty("org.eclipse.swt.browser.EdgeDir");
    private static boolean runtimeOverridden;
    private static final Map<Composite, Runnable> panels = new HashMap<>();
    static void reloadRuntime() {
        for (Runnable retry : java.util.List.copyOf(panels.values())) retry.run();
    }
    static Composite create(Composite parent, IWorkbenchWindow window, Runnable escape) {
        return create(parent, window, escape, null, null);
    }
    static Composite create(Composite parent, IWorkbenchWindow window, Runnable escape, Path repoPath, JsonObject history) {
        Composite pane = new Composite(parent, SWT.NONE); pane.setLayout(new FillLayout());
        Path path = repoPath == null ? selectedRepository(window) : repoPath;
        if (path == null) {
            Button choose = new Button(pane, SWT.PUSH); choose.setText("Open Git repository…");
            choose.addListener(SWT.Selection, e -> {
                String dir = new DirectoryDialog(pane.getShell()).open();
                if (dir == null) return;
                Path repo = CorePlugin.repository(Path.of(dir));
                if (repo == null) { choose.setText("Choose a directory inside a Git repository…"); return; }
                choose.dispose(); show(pane, window, repo, escape, history); pane.layout();
            });
        } else if (window.getActivePage().getInput() instanceof WorktreeInput) {
            Shell shell = pane.getShell();
            // Let the linked workbench show its native window before Edge/WebKit creates its surface.
            Runnable openBrowser = () -> pane.getDisplay().asyncExec(() -> {
                if (!pane.isDisposed()) { show(pane, window, path, escape, history); pane.layout(); }
            });
            if (shell.isVisible()) openBrowser.run();
            else shell.addListener(SWT.Show, new Listener() {
                @Override public void handleEvent(Event event) {
                    shell.removeListener(SWT.Show, this);
                    openBrowser.run();
                }
            });
        } else show(pane, window, path, escape, history);
        return pane;
    }
    private static final class WorktreeInput implements IAdaptable {
        final Path path;
        WorktreeInput(Path path) { this.path = path; }
        @Override public <T> T getAdapter(Class<T> type) { return type.isInstance(path) ? type.cast(path) : null; }
    }
    private static Path selectedRepository(IWorkbenchWindow window) {
        IWorkbenchPage page = window.getActivePage();
        if (page.getInput() instanceof WorktreeInput) return ((WorktreeInput)page.getInput()).path;
        Object selected = page.getSelection() instanceof IStructuredSelection ? ((IStructuredSelection)page.getSelection()).getFirstElement() : null;
        IResource file = selected instanceof IAdaptable ? ((IAdaptable)selected).getAdapter(IResource.class) : null;
        if (file == null && page.getActiveEditor() != null) file = page.getActiveEditor().getEditorInput().getAdapter(IResource.class);
        if (file != null && file.getLocation() != null) return CorePlugin.repository(file.getLocation().toFile().toPath());
        for (IProject project : ResourcesPlugin.getWorkspace().getRoot().getProjects()) {
            if (project.isAccessible() && project.getLocation() != null) {
                Path repo = CorePlugin.repository(project.getLocation().toFile().toPath());
                if (repo != null) return repo;
            }
        }
        return null;
    }
    private static void show(Composite pane, IWorkbenchWindow window, Path repo, Runnable escape, JsonObject history) {
        Runnable retry = () -> {
            for (Control control : pane.getChildren()) control.dispose();
            show(pane, window, repo, escape, history);
            pane.layout(true, true);
        };
        if (panels.put(pane, retry) == null) pane.addDisposeListener(event -> panels.remove(pane));
        if (UIPlugin.get().getPreferenceStore().getBoolean("native")) { new NativePanel(pane, repo, retry); return; }
        try {
            String fixed = UIPlugin.get().getPreferenceStore().getString("edgeDir").trim();
            if (!fixed.isEmpty()) {
                if (!Preferences.validRuntime(fixed)) throw new IllegalArgumentException("WebView2 Runtime 缺少 msedgewebview2.exe");
                System.setProperty("org.eclipse.swt.browser.EdgeDir", fixed);
            } else if (runtimeOverridden) {
                if (initialRuntime == null) System.clearProperty("org.eclipse.swt.browser.EdgeDir");
                else System.setProperty("org.eclipse.swt.browser.EdgeDir", initialRuntime);
            }
            runtimeOverridden = !fixed.isEmpty();
        } catch (RuntimeException failure) {
            CorePlugin.log(failure); new NativePanel(pane, repo, retry); return;
        }
        Runnable open = () -> openGraphical(pane, window, repo, escape, history, retry);
        if (EdgeStartup.required()) EdgeStartup.prepare(pane, open, () -> new NativePanel(pane, repo, retry));
        else open.run();
    }
    private static void openGraphical(Composite pane, IWorkbenchWindow window, Path repo, Runnable escape, JsonObject history, Runnable retry) {
        Display display = pane.getDisplay();
        Browser browser;
        try {
            browser = new Browser(pane, Platform.OS_WIN32.equals(Platform.getOS()) ? SWT.EDGE : SWT.WEBKIT);
            EdgeStartup.attached(browser);
            if (UIPlugin.get().getBundle().getEntry("web/index.html") == null) {
                browser.dispose(); throw new IllegalStateException("Workbench assets missing");
            }
        } catch (SWTError | RuntimeException failure) {
            CorePlugin.log(failure); new NativePanel(pane, repo, retry); return;
        }
        String theme = Platform.getPreferencesService().getString("org.eclipse.e4.ui.css.swt.theme", "themeid", "", null);
        org.eclipse.swt.graphics.RGB background = pane.getBackground().getRGB();
        boolean dark = theme.toLowerCase(Locale.ROOT).contains("dark")
            || (299 * background.red + 587 * background.green + 114 * background.blue < 128000);
        AtomicBoolean disposed = new AtomicBoolean();
        CompletableFuture<WebSession> opening = CompletableFuture.supplyAsync(() -> {
            try {
                return new WebSession(frame -> {
                    String method = frame.get("method").getAsString();
                    if (method.equals("host.escape")) display.asyncExec(() -> { if (!pane.isDisposed()) escape.run(); });
                    else if (method.equals("host.openFile") || method.equals("host.openCompare")) {
                        JsonObject params = frame.getAsJsonObject("params");
                        CompletableFuture.runAsync(() -> EditorHandler.navigate(window, repo, method, params, () -> {
                            if (pane.isDisposed() || pane.getShell() == window.getShell()) return;
                            pane.getShell().setData("loomgit.navigated", Boolean.TRUE);
                            escape.run();
                        }));
                    }
                    else if (method.equals("host.openWorktree")) {
                        Path target = Path.of(frame.getAsJsonObject("params").get("path").getAsString());
                        display.syncExec(() -> {
                            try {
                                PlatformUI.getWorkbench().openWorkbenchWindow("com.loomgit.eclipse.perspective", new WorktreeInput(target));
                            } catch (WorkbenchException err) { throw new IllegalStateException(err); }
                        });
                    }
                    else if (method.equals("repository.changed")) CorePlugin.get().refresh(repo);
                    else if (method.equals("host.status")) {
                        Set<Path> paths = new HashSet<>();
                        for (JsonElement p : frame.getAsJsonObject("params").getAsJsonArray("paths")) paths.add(repo.resolve(p.getAsString()).normalize());
                        CorePlugin.get().status(repo, paths); Decorator.update();
                    }
                });
            } catch (Exception e) { throw new CompletionException(e); }
        });
        browser.addListener(SWT.Dispose, e -> { disposed.set(true); opening.thenAcceptAsync(WebSession::close); });
        opening.whenComplete((session, failure) -> {
            if (disposed.get()) return;
            display.asyncExec(() -> {
                if (browser.isDisposed()) return;
                if (failure != null) { CorePlugin.log(failure); browser.dispose(); new NativePanel(pane, repo, retry); pane.layout(); return; }
                browser.addLocationListener(new LocationAdapter() {
                    @Override public void changing(LocationEvent e) {
                        e.doit = e.location.equals("about:blank") || e.location.startsWith(session.origin + "/index.html");
                    }
                });
                browser.setUrl(session.url(repo, dark, history));
                browser.setFocus();
            });
        });
    }
}
