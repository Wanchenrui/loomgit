package com.loomgit.eclipse.ui;

import org.eclipse.ui.plugin.AbstractUIPlugin;
import org.osgi.framework.BundleContext;

public final class UIPlugin extends AbstractUIPlugin {
    private static UIPlugin instance;
    @Override public void start(BundleContext context) throws Exception {
        super.start(context);
        instance = this;
        EditorBlame.start();
    }
    @Override public void stop(BundleContext context) throws Exception {
        ProjectSessions.stop();
        instance = null;
        super.stop(context);
    }
    public static UIPlugin get() { return instance; }
}
