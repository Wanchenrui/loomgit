package com.loomgit.eclipse.ui;

import java.io.*;
import java.nio.file.*;
import java.util.Base64;
import java.util.concurrent.CompletionException;
import com.google.gson.JsonObject;
import com.loomgit.eclipse.core.NativeClient;
import org.eclipse.compare.*;
import org.eclipse.compare.structuremergeviewer.*;
import org.eclipse.core.resources.IFile;
import org.eclipse.core.runtime.CoreException;
import org.eclipse.core.runtime.IProgressMonitor;
import org.eclipse.swt.graphics.Image;
import org.eclipse.ui.IWorkbenchWindow;

final class NativeCompare extends CompareEditorInput {
    private final DiffNode difference;

    private static final class Side implements ITypedElement, IEncodedStreamContentAccessor {
        private final String name, charset;
        private final byte[] bytes;
        Side(String name, String charset, byte[] bytes) {
            this.name = name;
            this.charset = charset;
            this.bytes = bytes;
        }
        @Override public String getName() { return name; }
        @Override public String getType() { return TEXT_TYPE; }
        @Override public Image getImage() { return null; }
        @Override public String getCharset() { return charset; }
        @Override public InputStream getContents() { return new ByteArrayInputStream(bytes); }
    }
    private NativeCompare(String name, String revision, Side base, Side left, Side right) {
        super(new CompareConfiguration());
        CompareConfiguration config = getCompareConfiguration();
        config.setLeftEditable(false);
        config.setRightEditable(false);
        config.setLeftLabel((base == null ? revision : "Index") + "  " + name);
        config.setRightLabel("Worktree  " + name);
        config.setAncestorLabel("HEAD  " + name);
        setTitle("LoomGit  " + name);
        int kind = Differencer.CHANGE;
        if (base != null) kind |= Differencer.CONFLICTING;
        difference = new DiffNode(null, kind, base, left, right);
    }
    @Override protected Object prepareInput(IProgressMonitor monitor) { return difference; }

    private static byte[] read(NativeClient client, Path repo, IFile file, String revision) {
        JsonObject params = ProjectSessions.params(repo);
        params.addProperty("path", EditorHandler.relative(repo, file));
        params.addProperty("revision", revision);
        String encoded = client.call("repository.file", params).join().getAsJsonObject().get("bytes").getAsString();
        return Base64.getDecoder().decode(encoded);
    }
    static void open(IWorkbenchWindow window, Path repo, IFile file, String revision, boolean threeWay, Runnable navigated) {
        try {
            Path path = file.getLocation().toFile().toPath();
            if (!path.toRealPath().startsWith(repo.toRealPath())) throw new IOException("文件路径超出仓库");
            if (Files.size(path) > 8 * 1024 * 1024) throw new IOException("文件超过 8 MiB");
            String charset = file.getCharset();
            String name = file.getName();
            NativeClient client = ProjectSessions.client(repo).join();
            Side base = threeWay ? new Side(name, charset, read(client, repo, file, "HEAD")) : null;
            Side left = new Side(name, charset, read(client, repo, file, threeWay ? "INDEX" : revision));
            Side right = new Side(name, charset, Files.readAllBytes(path));
            EditorHandler.later(window, () -> {
                NativeCompare input = new NativeCompare(name, revision, base, left, right);
                CompareUI.openCompareEditorOnPage(input, window.getActivePage());
                navigated.run();
                window.getShell().forceActive();
            });
        } catch (CoreException | IOException e) { throw new CompletionException(e); }
    }
}
