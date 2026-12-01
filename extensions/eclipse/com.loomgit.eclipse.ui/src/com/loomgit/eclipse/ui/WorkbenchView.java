package com.loomgit.eclipse.ui;

import org.eclipse.swt.widgets.*;
import org.eclipse.ui.part.ViewPart;

public final class WorkbenchView extends ViewPart {
    private Composite panel;
    @Override public void createPartControl(Composite parent) {
        panel = WorkbenchPanel.create(parent, getSite().getWorkbenchWindow(), () -> getSite().getPage().hideView(this));
    }
    @Override public void setFocus() { if (panel != null && !panel.isDisposed()) panel.setFocus(); }
}
