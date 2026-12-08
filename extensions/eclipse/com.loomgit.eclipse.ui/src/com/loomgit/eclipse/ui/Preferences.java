package com.loomgit.eclipse.ui;

import java.nio.file.*;
import org.eclipse.jface.preference.*;
import org.eclipse.ui.*;

public final class Preferences extends FieldEditorPreferencePage implements IWorkbenchPreferencePage {
    static boolean validRuntime(String directory) {
        if (directory == null || directory.isBlank()) return false;
        try {
            Path root = Path.of(directory);
            return root.isAbsolute() && Files.isRegularFile(root.resolve("msedgewebview2.exe"));
        } catch (InvalidPathException error) { return false; }
    }
    public Preferences() { super(GRID); }
    @Override public void init(IWorkbench workbench) { setPreferenceStore(UIPlugin.get().getPreferenceStore()); }
    @Override public boolean performOk() {
        IPreferenceStore store = getPreferenceStore();
        String oldPath = store.getString("edgeDir");
        boolean oldNative = store.getBoolean("native");
        if (!super.performOk()) return false;
        if (oldNative != store.getBoolean("native") || !oldPath.equals(store.getString("edgeDir")))
            getControl().getDisplay().asyncExec(WorkbenchPanel::reloadRuntime);
        return true;
    }
    @Override protected void createFieldEditors() {
        DirectoryFieldEditor runtime = new DirectoryFieldEditor("edgeDir", "WebView2 Fixed Runtime 目录", getFieldEditorParent()) {
            @Override protected boolean doCheckState() {
                String path = getStringValue().trim();
                return path.isEmpty() || validRuntime(path);
            }
        };
        runtime.setValidateStrategy(StringFieldEditor.VALIDATE_ON_KEY_STROKE);
        runtime.setErrorMessage("请选择包含 msedgewebview2.exe 的目录，留空使用系统运行时。");
        addField(runtime);
        addField(new BooleanFieldEditor("native", "Use the native staging panel", getFieldEditorParent()));
    }
}
