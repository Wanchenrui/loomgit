package com.loomgit.eclipse.ui;

import java.nio.file.Path;
import com.google.gson.JsonObject;
import org.eclipse.core.commands.*;
import org.eclipse.jface.viewers.ISelection;
import org.eclipse.jface.viewers.ISelectionProvider;
import org.eclipse.swt.*;
import org.eclipse.swt.graphics.Rectangle;
import org.eclipse.swt.layout.FillLayout;
import org.eclipse.swt.widgets.*;
import org.eclipse.ui.*;
import org.eclipse.ui.handlers.HandlerUtil;

public final class OpenHandler extends AbstractHandler {
    @Override public Object execute(ExecutionEvent event) {
        IWorkbenchWindow window = HandlerUtil.getActiveWorkbenchWindow(event);
        if (window != null) open(window, null, null);
        return null;
    }
    static void open(IWorkbenchWindow window, Path repo, JsonObject history) {
        IEditorPart editor = window.getActivePage().getActiveEditor();
        ISelectionProvider provider = editor == null ? null : editor.getSite().getSelectionProvider();
        ISelection selection = provider == null ? null : provider.getSelection();
        Shell shell = new Shell(window.getShell(), SWT.SHELL_TRIM | SWT.RESIZE);
        shell.setText("LoomGit Workbench");
        shell.setLayout(new FillLayout());
        Rectangle bounds = window.getShell().getBounds();
        int w = Math.min(1200, Math.max(300, bounds.width - 64));
        int h = Math.min(800, Math.max(240, bounds.height - 64));
        shell.setBounds(bounds.x + (bounds.width - w) / 2, bounds.y + (bounds.height - h) / 2, w, h);
        shell.addListener(SWT.Traverse, e -> {
            if (e.detail == SWT.TRAVERSE_ESCAPE) { e.doit = false; shell.close(); }
        });
        shell.addListener(SWT.Dispose, e -> {
            if (Boolean.TRUE.equals(shell.getData("loomgit.navigated"))) return;
            if (editor != null && editor.getSite().getPage() != null) window.getShell().getDisplay().asyncExec(() -> {
                if (!window.getShell().isDisposed()) {
                    window.getShell().forceActive();
                    editor.getSite().getPage().activate(editor);
                    if (provider != null && selection != null) provider.setSelection(selection);
                    editor.setFocus();
                }
            });
        });
        WorkbenchPanel.create(shell, window, shell::close, repo, history);
        shell.open();
    }
}
