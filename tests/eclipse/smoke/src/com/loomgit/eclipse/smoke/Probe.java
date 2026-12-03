package com.loomgit.eclipse.smoke;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.time.Duration;
import java.util.concurrent.*;


import org.eclipse.core.resources.*;
import org.eclipse.core.runtime.Platform;
import org.eclipse.jface.bindings.Binding;
import org.eclipse.jface.bindings.keys.KeySequence;
import org.eclipse.jface.text.TextSelection;
import org.eclipse.swt.browser.Browser;
import org.eclipse.swt.widgets.*;
import org.eclipse.ui.*;
import org.eclipse.ui.ide.IDE;
import org.eclipse.ui.keys.IBindingService;
import org.eclipse.ui.handlers.IHandlerService;
import org.eclipse.ui.texteditor.ITextEditor;

public final class Probe implements IStartup {
    private Display display;
    private IWorkbenchWindow window;
    private ITextEditor editor;
    private IProject project;
    private Browser browser;
    private Path repo, result;
    private final java.util.concurrent.atomic.AtomicInteger bridgeEvents = new java.util.concurrent.atomic.AtomicInteger();
    private final StringBuilder checks = new StringBuilder();

    @Override public void earlyStartup() {
        String file = System.getProperty("loomgit.smoke.result");
        if (file == null) return;
        result = Path.of(file);
        display = PlatformUI.getWorkbench().getDisplay();
        try {
            run();
            System.out.println("LOOMGIT_SMOKE PASS");
            Files.writeString(result, checks + "PASS\n");
            Files.createFile(result.resolveSibling("passed"));
        } catch (Throwable e) {
            StringWriter error = new StringWriter(); e.printStackTrace(new PrintWriter(error));
            System.out.println("LOOMGIT_SMOKE FAIL " + e.toString().replaceAll("\\s+", " "));
            try { Files.writeString(result, checks + "FAIL\n" + error); Files.createFile(result.resolveSibling("failed")); } catch (IOException ignored) {}
        } finally { display.asyncExec(() -> PlatformUI.getWorkbench().close()); }
    }
    private <T> T ui(Callable<T> call) throws Exception {
        FutureTask<T> task = new FutureTask<>(call); display.syncExec(task); return task.get();
    }
    private void check(String label, boolean ok) {
        if (!ok) throw new AssertionError(label);
        checks.append(label).append('\n');
        System.out.println("LOOMGIT_SMOKE " + label);
        try { Files.writeString(result.resolveSibling("progress.txt"), checks.toString()); } catch (IOException ignored) {}
    }
    private void until(String name, Callable<Boolean> probe) throws Exception {
        long deadline = System.nanoTime() + Duration.ofSeconds(60).toNanos();
        while (System.nanoTime() < deadline) { if (probe.call()) { check(name, true); return; } Thread.sleep(125); }
        String debug = "";
        if (browser != null && !ui(() -> browser.isDisposed()))
            debug = String.valueOf(ui(() -> browser.evaluate("return Array.from(document.querySelectorAll('[role=alert]')).map(x=>x.innerText).join(' ')+' '+document.body.innerText.slice(0,1800)")));
        if (editor != null) debug += ui(() -> {
            Control focus = display.getFocusControl();
            IWorkbenchPart part = window.getActivePage().getActivePart();
            return " [part=" + (part == null ? "none" : part.getTitle()) + ", caret=" + ((TextSelection)editor.getSelectionProvider().getSelection()).getOffset()
                + ", focus=" + (focus == null ? "none" : focus.getClass().getSimpleName()) + "]";
        });
        throw new AssertionError("Timeout: " + name + " " + debug);
    }
    private String git(String... args) throws Exception {
        java.util.List<String> command = new java.util.ArrayList<>();
        command.add("git"); command.add("-C"); command.add(repo.toString());
        java.util.Collections.addAll(command, args);
        Process p = new ProcessBuilder(command).redirectErrorStream(true).start();
        String s = new String(p.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        return p.waitFor() == 0 ? s.replace("\r\n", "\n") : "";
    }
    private Browser find(Composite parent) {
        for (Control c : parent.getChildren()) {
            if (c instanceof Browser) return (Browser)c;
            if (c instanceof Composite) { Browser nested = find((Composite)c); if (nested != null) return nested; }
        }
        return null;
    }
    private boolean js(String code) throws Exception {
        return Boolean.TRUE.equals(ui(() -> browser.evaluate(code)));
    }
    private Control widget(Composite root, java.util.function.Predicate<Control> filter) {
        for (Control control : root.getChildren()) {
            if (filter.test(control)) return control;
            if (control instanceof Composite) {
                Control child = widget((Composite)control, filter);
                if (child != null) return child;
            }
        }
        return null;
    }
    private void listenToEGit() throws Exception {
        org.osgi.framework.Bundle egit = Platform.getBundle("org.eclipse.egit.core");
        org.osgi.framework.Bundle jgit = Platform.getBundle("org.eclipse.jgit");
        Class<?> mapping = egit.loadClass("org.eclipse.egit.core.project.RepositoryMapping");
        java.lang.reflect.Method get = mapping.getMethod("getMapping", IProject.class);
        if (get.invoke(null, project) == null) {
            Class<?> connect = egit.loadClass("org.eclipse.egit.core.op.ConnectProviderOperation");
            Object op = connect.getConstructor(IProject.class, File.class).newInstance(project, repo.resolve(".git").toFile());
            connect.getMethod("execute", org.eclipse.core.runtime.IProgressMonitor.class).invoke(op, new Object[]{null});
        }
        Object repository = mapping.getMethod("getRepository").invoke(get.invoke(null, project));
        Object listeners = jgit.loadClass("org.eclipse.jgit.lib.Repository").getMethod("getListenerList").invoke(repository);
        Class<?> type = jgit.loadClass("org.eclipse.jgit.events.IndexChangedListener");
        Object listener = java.lang.reflect.Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, (proxy, method, args) -> {
            if (method.getName().equals("onIndexChanged")) {
                for (StackTraceElement frame : Thread.currentThread().getStackTrace())
                    if (frame.getClassName().equals("com.loomgit.eclipse.egit.bridge.Bridge")) { bridgeEvents.incrementAndGet(); break; }
            }
            return null;
        });
        jgit.loadClass("org.eclipse.jgit.events.ListenerList").getMethod("addIndexChangedListener",type).invoke(listeners,listener);
    }
    private void nativeFallback() throws Exception {
        org.eclipse.core.runtime.preferences.InstanceScope.INSTANCE.getNode("com.loomgit.eclipse.ui").putBoolean("native", true);
        ui(() -> { window.getService(IHandlerService.class).executeCommand("com.loomgit.eclipse.open", null); return null; });
        until("native SWT selected and staged external file", () -> ui(() -> {
            for (Shell shell : display.getShells()) {
                if (shell.isDisposed() || !shell.getText().equals("LoomGit Workbench") || find(shell) != null) continue;
                org.eclipse.swt.widgets.List list = (org.eclipse.swt.widgets.List)widget(shell, c -> c instanceof org.eclipse.swt.widgets.List);
                Button button = (Button)widget(shell, c -> c instanceof Button && ((Button)c).getText().equals("Stage"));
                if (list == null || button == null || !button.isEnabled()) continue;
                for (int i=0; i<list.getItemCount(); i++) if (list.getItem(i).endsWith("  external-refresh.txt")) {
                    list.setSelection(i); button.notifyListeners(org.eclipse.swt.SWT.Selection, new Event()); return true;
                }
            }
            return false;
        }));
        until("native index contains external change", () -> git("show", ":external-refresh.txt").equals("external\n"));
        until("native SWT submitted multiline message", () -> ui(() -> {
            for (Shell shell : display.getShells()) {
                if (shell.isDisposed() || !shell.getText().equals("LoomGit Workbench")) continue;
                Text message = (Text)widget(shell, c -> c instanceof Text);
                Button button = (Button)widget(shell, c -> c instanceof Button && ((Button)c).getText().equals("Commit staged"));
                if (message == null || button == null || !button.isEnabled()) continue;
                message.setText("test: SWT fallback\n\nbody"); button.notifyListeners(org.eclipse.swt.SWT.Selection, new Event()); return true;
            }
            return false;
        }));
        until("native commit persisted", () -> git("log","-1","--format=%B").trim().equals("test: SWT fallback\n\nbody"));
        ui(() -> { for(Shell shell : display.getShells()) if (!shell.isDisposed() && shell.getText().equals("LoomGit Workbench")) shell.close(); return null; });
    }
    private void run() throws Exception {
        boolean egit = Boolean.getBoolean("loomgit.smoke.egit");
        check("Product " + Platform.getProduct().getId() + " / Java " + System.getProperty("java.runtime.version"), Platform.getProduct() != null);
        check("EGit presence = " + egit, (Platform.getBundle("org.eclipse.egit.ui") != null) == egit);
        if (!egit) check("CDT target", Platform.getBundle("org.eclipse.cdt.core") != null);
        org.eclipse.core.runtime.preferences.IEclipsePreferences prefs = org.eclipse.core.runtime.preferences.InstanceScope.INSTANCE.getNode(ResourcesPlugin.PI_RESOURCES);
        prefs.putBoolean(ResourcesPlugin.PREF_AUTO_REFRESH, false);
        prefs.putBoolean(ResourcesPlugin.PREF_LIGHTWEIGHT_AUTO_REFRESH, false);
        project = ResourcesPlugin.getWorkspace().getRoot().getProject("probe");
        project.create(null); project.open(null);
        boolean cdtEditor = Boolean.getBoolean("loomgit.smoke.cdtEditor");
        if (cdtEditor) {
            Class.forName("com.loomgit.eclipse.smoke.CdtFixture").getMethod("configure", IProject.class).invoke(null, project);
            check("CDT project nature active", project.hasNature("org.eclipse.cdt.core.cnature"));
        }
        project.refreshLocal(IResource.DEPTH_INFINITE, null);
        repo = project.getLocation().toFile().toPath();
        if (egit) listenToEGit();
        ui(() -> {
            window = PlatformUI.getWorkbench().getActiveWorkbenchWindow();
            if (window == null) window = PlatformUI.getWorkbench().getWorkbenchWindows()[0];
            if (PlatformUI.getWorkbench().getIntroManager().getIntro() != null)
                PlatformUI.getWorkbench().getIntroManager().closeIntro(PlatformUI.getWorkbench().getIntroManager().getIntro());
            String editorId = cdtEditor ? "org.eclipse.cdt.ui.editor.CEditor" : "org.eclipse.ui.DefaultTextEditor";
            editor = (ITextEditor)IDE.openEditor(window.getActivePage(), project.getFile(cdtEditor ? "focus.c" : "sample.txt"), editorId, true);
            if (cdtEditor) check("CDT C editor active", editor.getSite().getId().equals(editorId));
            editor.selectAndReveal(2, 0);
            IBindingService keys = window.getService(IBindingService.class);
            Binding bound = keys.getPerfectMatch(KeySequence.getInstance("ALT+G"));
            if (bound == null || !bound.getParameterizedCommand().getId().equals("com.loomgit.eclipse.open")) throw new AssertionError("Alt+G binding missing");
            window.getService(IHandlerService.class).executeCommand(bound.getParameterizedCommand(), null);
            return null;
        });
        until("Alt+G opened the SWT browser", () -> ui(() -> {
            for (Shell shell : display.getShells()) if (!shell.isDisposed() && shell.getText().equals("LoomGit Workbench")) browser = find(shell);
            return browser != null;
        }));
        until("encrypted RPC displayed the working tree", () -> js("return !!document.querySelector('.lg-code-line.add')"));
        js("document.querySelector('[data-section=collaboration]').click(); return true");
        until("Open plugin management in installed host", () -> js("const b=[...document.querySelectorAll('[data-row]')].find(b=>b.textContent==='插件管理');if(!b)return false;b.click();return true"));
        until("Packaged embedded diff plugin enabled", () -> js("return [...document.querySelectorAll('.lg-plugin')].some(p=>p.innerText.includes('loomgit.embedded-diff')&&p.innerText.includes('diff.structured')&&p.querySelector('input:checked'))"));
        js("document.querySelector('[data-section=changes]').click(); return true");
        until("Returned to repository diff", () -> js("return !!document.querySelector('.lg-code-line.add')"));
        if (!egit) until("standalone dirty file decorator returned [M]", () -> ui(() -> {
            var manager = PlatformUI.getWorkbench().getDecoratorManager();
            if (!manager.getEnabled("com.loomgit.eclipse.dirty")) return false;
            String label = manager.getLabelDecorator().decorateText("sample.txt", project.getFile("sample.txt"));
            return label != null && label.contains("[M]");
        }));
        js("document.querySelector('.lg-code-line.add').click(); return true");
        until("one line selected", () -> js("return document.querySelector('.lg-selection-tools span').textContent.includes('1 行') && !!document.querySelector('.lg-selection-tools button:not(:disabled)')"));
        js("document.querySelector('.lg-selection-tools button').click(); return true");
        until("index contains only selected-add", () -> git("show", ":sample.txt").equals("base\nselected-add\n"));
        until("commit shortcut enabled", () -> js("const b=Array.from(document.querySelectorAll('.lg-keys button')).find(b=>b.querySelector('kbd')?.textContent==='C'); if(!b||b.disabled)return false;b.click();return true"));
        until("commit drawer", () -> js("return !!document.querySelector('.lg-drawer textarea')"));
        js("const a=document.querySelector('textarea');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(a,'test: Eclipse host\\n\\nmultiline body');a.dispatchEvent(new Event('input',{bubbles:true}));return true");
        until("commit enabled", () -> js("return !document.querySelector('.lg-drawer .lg-primary').disabled"));
        js("document.querySelector('.lg-drawer .lg-primary').click();return true");
        until("multiline commit through workbench", () -> git("log", "-1", "--format=%B").trim().equals("test: Eclipse host\n\nmultiline body"));
        check("unselected change kept", git("show", "HEAD:sample.txt").equals("base\nselected-add\n") && git("diff").contains("+remaining-add"));
        until("discard remaining selected line to trash", () -> js(
            "const line=[...document.querySelectorAll('.lg-code-line.add')].find(x=>x.textContent.includes('remaining-add'));"
            + "const tools=document.querySelector('.lg-selection-tools');"
            + "if(!line||!tools)return false;"
            + "if(!tools.querySelector('span')?.textContent.includes('1 行')){line.click();return false;}"
            + "const d=[...tools.querySelectorAll('button')].find(b=>b.querySelector('kbd')?.textContent==='D');"
            + "if(!d||d.disabled)return false;d.click();return true"));
        until("safe discard preserved commit and created trash ref", () -> git("hash-object","--no-filters","--","sample.txt").trim().equals(git("rev-parse","HEAD:sample.txt").trim()) && !git("for-each-ref","--format=%(refname)","refs/loomgit/trash").isBlank());
        String discardedRef = git("for-each-ref","--format=%(refname)","refs/loomgit/trash").trim().split("\\s+")[0];
        js("document.querySelector('[data-section=recovery]').click();return true");
        until("trash.list returned the source file", () -> js("const row=Array.from(document.querySelectorAll('.lg-group.is-open .lg-row')).find(b=>b.querySelector('strong')?.textContent==='sample.txt');if(!row)return false;row.click();return true"));
        until("trash.restore enabled", () -> js("const b=Array.from(document.querySelectorAll('button')).find(b=>b.textContent==='恢复原文件');if(!b||b.disabled)return false;b.click();return true"));
        until("trash.restore recovered the original raw blob", () -> {
            return git("hash-object","--no-filters","--","sample.txt").trim().equals(git("rev-parse",discardedRef+":data").trim())
                && git("diff","--","sample.txt").contains("+remaining-add");
        });
        js("document.querySelector('[data-section=changes]').click();return true");
        until("restored worktree line can be selected again", () -> js("const line=Array.from(document.querySelectorAll('.lg-code-line.add')).find(b=>b.textContent.includes('remaining-add'));if(!line)return false;line.click();return true"));
        until("restored selection ready for staging", () -> js("return document.querySelector('.lg-selection-tools span')?.textContent.includes('1 行') && !!document.querySelector('.lg-selection-tools button:not(:disabled)')"));
        Files.createFile(result.resolveSibling("request-external"));
        until("IResource.refreshLocal observed external file", () -> project.getFile("external-refresh.txt").exists());
        if (cdtEditor) {
            var translationUnit = Class.forName("com.loomgit.eclipse.smoke.CdtFixture").getMethod("isTranslationUnit", IFile.class);
            IFile external = project.getFile("external-refresh.c");
            until("external C file appeared in CDT model", () -> external.exists() && Boolean.TRUE.equals(translationUnit.invoke(null, external)));
        }
        if (egit) until("LoomGit bridge dispatched IndexChangedEvent to JGit", () -> bridgeEvents.get() > 0);
        Files.writeString(repo.resolve(".git/info/exclude"), "\nDebug/\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        byte[] objectBytes = {0, (byte)0xca, 12, (byte)0xff};
        Path object = Files.createDirectories(repo.resolve("Debug")).resolve("main.o");
        Files.write(object, objectBytes);
        java.nio.file.attribute.FileTime compiled = Files.getLastModifiedTime(object);
        Path linked = result.resolveSibling("linked-worktree").toAbsolutePath();
        String location = linked.toString().replace('\\','/').replace("'","\\'");
        js("document.querySelector('[data-section=shelves]').click(); return true");
        until("worktree creation form", () -> js("return !!document.querySelector('.lg-assets input[name=revision]:enabled')"));
        js("document.querySelector('.lg-assets input[type=checkbox]:checked')?.click();return true");
        long addStarted = System.nanoTime();
        js("const input=document.querySelector('.lg-assets input[name=path]');input.value='"+location+"';input.form.requestSubmit();return true");
        until("created linked worktree row", () -> js("const row=Array.from(document.querySelectorAll('[data-row]')).find(r=>r.querySelector('small')?.textContent.replaceAll('\\\\','/').toLowerCase()==='"+location.toLowerCase(java.util.Locale.ROOT)+"');row?.click();return !!row"));
        long worktreeAddMs = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - addStarted);
        check("worktreeAddMs=" + worktreeAddMs, Files.isRegularFile(linked.resolve(".git")));
        check("Original object preserved after checkout", java.util.Arrays.equals(objectBytes, Files.readAllBytes(object)) && compiled.equals(Files.getLastModifiedTime(object)));
        String openButton = "Array.from(document.querySelectorAll('.lg-assets button')).find(b=>b.textContent==='在新窗口打开' && !b.disabled)";
        until("open linked worktree button", () -> js("return !!(" + openButton + ")"));
        long started = System.nanoTime();
        long[] windowMs = {0};
        IWorkbenchWindow[] linkedWindow = new IWorkbenchWindow[1];
        js("(" + openButton + ").click();return true");
        until("host.openWorktree opened a native window for the linked checkout", () -> ui(() -> {
            for (IWorkbenchWindow opened : PlatformUI.getWorkbench().getWorkbenchWindows()) {
                if (opened == window || opened.getActivePage() == null || opened.getActivePage().getInput() == null) continue;
                Path input = opened.getActivePage().getInput().getAdapter(Path.class);
                if (input != null && opened.getShell().isVisible() && Files.isSameFile(input,linked)) {
                    windowMs[0] = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started);
                    linkedWindow[0] = opened;
                    return true;
                }
            }
            return false;
        }));
        check("openWorktreeVisibleMs=" + windowMs[0], windowMs[0] >= 0);
        until("Linked workbench opened its repository", () -> ui(() -> {
            Browser child = find(linkedWindow[0].getShell());
            if (child == null) return false;
            // Older vendor SWT exposes the Browser control before Edge creates ICoreWebView2.
            try {
                if (!child.getUrl().startsWith("http://127.0.0.1:")) return false;
                return Boolean.TRUE.equals(child.evaluate("return document.querySelector('.lg-repo-label')?.title.replaceAll('\\\\','/').toLowerCase()==='"+location.toLowerCase(java.util.Locale.ROOT)+"'"));
            } catch (NullPointerException | org.eclipse.swt.SWTException notReady) {
                return false;
            }
        }));
        ui(() -> {
            linkedWindow[0].close();
            window.getShell().forceActive();
            browser.getShell().forceActive();
            return null;
        });
        until("worktree removal control ready", () -> js("const s=[...document.querySelectorAll('.lg-assets summary')].find(x=>x.textContent==='移除工作树');if(!s)return false;s.click();return true"));
        check("Submitted worktree.remove once", js("const b=[...document.querySelectorAll('.lg-assets button')].find(x=>x.textContent.startsWith('确认移除 '));if(!b||b.disabled)return false;b.click();return true"));
        until("Opened worktree removed on first attempt", () -> {
            if (js("return !!document.querySelector('.lg-alert')")) throw new AssertionError("worktree.remove returned an error");
            return Files.notExists(linked) && !git("worktree","list","--porcelain").contains("linked-worktree");
        });
        check("Original Debug/main.o bytes and mtime preserved",
            java.util.Arrays.equals(objectBytes, Files.readAllBytes(object)) && compiled.equals(Files.getLastModifiedTime(object)));
        Shell overlay = ui(() -> browser.getShell());
        js("window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));return true");
        until("Escape returned editor focus and caret", () -> ui(() -> {
            if (!overlay.isDisposed() || window.getActivePage().getActivePart() != editor) return false;
            TextSelection selection = (TextSelection)editor.getSelectionProvider().getSelection();
            return selection.getOffset() == 2 && display.getFocusControl() != null && display.getFocusControl().getShell() == window.getShell();
        }));
        nativeFallback();
        check("Worktree window visible under 2000 ms", windowMs[0] < 2000);
    }
}
