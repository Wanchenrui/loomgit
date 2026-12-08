package com.loomgit.eclipse.ui;

import java.io.IOException;
import java.nio.file.*;
import java.util.concurrent.*;
import com.google.gson.*;
import com.loomgit.eclipse.core.*;
import org.eclipse.core.commands.*;
import org.eclipse.core.resources.*;
import org.eclipse.core.runtime.IAdaptable;
import org.eclipse.jface.dialogs.MessageDialog;
import org.eclipse.jface.text.*;
import org.eclipse.jface.viewers.*;
import org.eclipse.swt.widgets.Display;
import org.eclipse.ui.*;
import org.eclipse.ui.handlers.HandlerUtil;
import org.eclipse.ui.ide.IDE;
import org.eclipse.ui.part.FileEditorInput;
import org.eclipse.ui.texteditor.ITextEditor;

public final class EditorHandler extends AbstractHandler {
    static IFile source(IEditorPart editor) {
        if (editor == null) return null;
        IEditorInput input = editor.getEditorInput();
        return input instanceof IFileEditorInput ? ((IFileEditorInput)input).getFile() : input.getAdapter(IFile.class);
    }
    @Override public Object execute(ExecutionEvent event) {
        IWorkbenchWindow window = HandlerUtil.getActiveWorkbenchWindow(event);
        if (window == null) return null;
        ISelection selection = HandlerUtil.getCurrentSelection(event);
        IEditorPart editor = HandlerUtil.getActiveEditor(event);
        Object item = selection instanceof IStructuredSelection ? ((IStructuredSelection)selection).getFirstElement() : null;
        IFile file = item instanceof IAdaptable ? ((IAdaptable)item).getAdapter(IFile.class)
            : source(editor);
        if (file == null || file.getLocation() == null) {
            MessageDialog.openInformation(window.getShell(), "LoomGit", "请在 Git 工程中选择文件。");
            return null;
        }
        String command = event.getCommand().getId();
        int line = selection instanceof ITextSelection ? ((ITextSelection)selection).getStartLine() + 1 : 1;
        CompletableFuture.runAsync(() -> {
            Path path = file.getLocation().toFile().toPath();
            Path repo = CorePlugin.repository(path);
            if (repo == null) throw new IllegalArgumentException("文件不在 Git 仓库中");
            if (command.endsWith(".history")) {
                history(window, repo, file, line);
            } else {
                NativeCompare.open(window, repo, file, command.endsWith(".compareIndex") ? "INDEX" : "HEAD", command.endsWith(".compare"), () -> {});
            }
        }).exceptionally(error -> { report(window, error); return null; });
        return null;
    }
    static CompletableFuture<JsonElement> query(IFile file, String method, int line) {
        Path path = file.getLocation().toFile().toPath();
        Path repo = CorePlugin.repository(path);
        if (repo == null) return CompletableFuture.failedFuture(new IOException("No Git repository"));
        JsonObject params = ProjectSessions.params(repo);
        params.addProperty("path", relative(repo, file));
        if (line > 0) {
            params.addProperty("startLine", line);
            params.addProperty("endLine", line);
        }
        return ProjectSessions.client(repo).thenCompose(client -> client.call(method, params));
    }
    static String relative(Path repo, IFile file) {
        return repo.relativize(file.getLocation().toFile().toPath()).toString().replace('\\', '/');
    }
    private static void history(IWorkbenchWindow window, Path repo, IFile file, int line) {
        CompletableFuture<JsonElement> blame = query(file, "repository.blame", line);
        CompletableFuture<JsonElement> lenses = query(file, "repository.codeLens", 0);
        JsonObject target = new JsonObject();
        target.addProperty("path", relative(repo, file));
        int span = Integer.MAX_VALUE;
        JsonObject selected = null;
        JsonElement result = lenses.exceptionally(error -> null).join();
        if (result != null) for (JsonElement item : result.getAsJsonObject().getAsJsonArray("lenses")) {
            JsonObject lens = item.getAsJsonObject();
            int from = lens.get("startLine").getAsInt(), to = lens.get("endLine").getAsInt();
            if (from <= line && line <= to && to - from < span) {
                selected = lens;
                span = to - from;
            }
        }
        if (selected != null && selected.get("count").getAsInt() == 0) {
            later(window, () -> MessageDialog.openInformation(window.getShell(), "LoomGit", "该声明尚未提交，暂无演进历史。"));
            return;
        }
        target.addProperty("startLine", selected == null ? line : selected.get("historyStart").getAsInt());
        target.addProperty("endLine", selected == null ? line : selected.get("historyEnd").getAsInt());
        JsonArray lines = blame.join().getAsJsonObject().getAsJsonArray("lines");
        if (lines.size() > 0 && !lines.get(0).getAsJsonObject().get("uncommitted").getAsBoolean())
            target.add("commit", lines.get(0).getAsJsonObject().get("commit"));
        later(window, () -> OpenHandler.open(window, repo, target));
    }
    static void navigate(IWorkbenchWindow window, Path repo, String method, JsonObject params, Runnable navigated) {
        try {
            Path source = repo.resolve(params.get("path").getAsString()).normalize();
            if (!source.startsWith(repo) || !source.toRealPath().startsWith(repo.toRealPath()))
                throw new IOException("文件路径超出仓库");
            IFile[] files = ResourcesPlugin.getWorkspace().getRoot().findFilesForLocationURI(source.toUri());
            IFile file = java.util.Arrays.stream(files).filter(IFile::isAccessible).findFirst()
                .orElseThrow(() -> new IOException("请先将源文件所在工程导入工作区"));
            if (method.equals("host.openCompare")) {
                String revision = params.has("revision") ? params.get("revision").getAsString() : "HEAD";
                NativeCompare.open(window, repo, file, revision, false, navigated);
                return;
            }
            int line = params.has("line") ? Math.max(1, params.get("line").getAsInt()) : 1;
            int column = params.has("column") ? Math.max(1, params.get("column").getAsInt()) : 1;
            later(window, () -> {
                try {
                    IWorkbenchPage page = window.getActivePage();
                    IEditorPart part = page.findEditor(new FileEditorInput(file));
                    if (part != null) page.activate(part);
                    else {
                        IEditorDescriptor descriptor = window.getWorkbench().getEditorRegistry().getDefaultEditor(file.getName());
                        part = descriptor != null && descriptor.isInternal()
                            ? IDE.openEditor(page, file, descriptor.getId(), true) : IDE.openEditor(page, file, true);
                    }
                    ITextEditor text = part instanceof ITextEditor ? (ITextEditor)part : part.getAdapter(ITextEditor.class);
                    if (text != null) {
                        IDocument document = text.getDocumentProvider().getDocument(text.getEditorInput());
                        IRegion region = document.getLineInformation(Math.min(line, document.getNumberOfLines()) - 1);
                        text.selectAndReveal(region.getOffset() + Math.min(column - 1, region.getLength()), 0);
                    }
                    navigated.run();
                    window.getShell().forceActive();
                    part.setFocus();
                } catch (PartInitException | BadLocationException error) { report(window, error); }
            });
        } catch (IOException | RuntimeException error) { report(window, error); }
    }
    static void later(IWorkbenchWindow window, Runnable action) {
        Display display = PlatformUI.getWorkbench().getDisplay();
        if (!display.isDisposed()) display.asyncExec(() -> {
            if (window.getShell() != null && !window.getShell().isDisposed() && window.getActivePage() != null) action.run();
        });
    }
    private static void report(IWorkbenchWindow window, Throwable error) {
        Throwable cause = error instanceof CompletionException ? error.getCause() : error;
        later(window, () -> MessageDialog.openError(window.getShell(), "LoomGit", String.valueOf(cause.getMessage())));
    }
}
