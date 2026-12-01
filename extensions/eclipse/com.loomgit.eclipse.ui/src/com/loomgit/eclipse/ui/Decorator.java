package com.loomgit.eclipse.ui;

import com.loomgit.eclipse.core.CorePlugin;
import org.eclipse.core.resources.IResource;
import org.eclipse.core.runtime.Platform;
import org.eclipse.jface.viewers.*;
import org.eclipse.ui.PlatformUI;

public final class Decorator extends LabelProvider implements ILightweightLabelDecorator {
    @Override public void decorate(Object item, IDecoration label) {
        if (item instanceof IResource && Platform.getBundle("org.eclipse.egit.ui") == null && CorePlugin.get().dirty((IResource)item))
            label.addSuffix("  [M]");
    }
    static void update() {
        if (!PlatformUI.isWorkbenchRunning()) return;
        PlatformUI.getWorkbench().getDisplay().asyncExec(() ->
            PlatformUI.getWorkbench().getDecoratorManager().update("com.loomgit.eclipse.dirty"));
    }
}
