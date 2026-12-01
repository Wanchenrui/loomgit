package com.loomgit.eclipse.ui;

import org.eclipse.ui.*;

public final class Perspective implements IPerspectiveFactory {
    @Override public void createInitialLayout(IPageLayout layout) {
        layout.addView(IPageLayout.ID_PROJECT_EXPLORER, IPageLayout.LEFT, 0.25f, layout.getEditorArea());
        layout.addView("com.loomgit.eclipse.view", IPageLayout.BOTTOM, 0.55f, layout.getEditorArea());
    }
}
