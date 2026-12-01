package com.loomgit.eclipse.ui;

import org.eclipse.jface.preference.*;
import org.eclipse.ui.*;

public final class Preferences extends FieldEditorPreferencePage implements IWorkbenchPreferencePage {
    public Preferences() { super(GRID); }
    @Override public void init(IWorkbench workbench) { setPreferenceStore(UIPlugin.get().getPreferenceStore()); }
    @Override protected void createFieldEditors() {
        addField(new DirectoryFieldEditor("edgeDir", "WebView2 Fixed Runtime directory (restart Eclipse after changing)", getFieldEditorParent()));
        addField(new BooleanFieldEditor("native", "Use the native staging panel", getFieldEditorParent()));
    }
}
