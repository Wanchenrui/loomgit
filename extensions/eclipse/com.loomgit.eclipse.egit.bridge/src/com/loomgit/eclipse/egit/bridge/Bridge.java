package com.loomgit.eclipse.egit.bridge;

import com.loomgit.eclipse.core.CorePlugin;
import java.io.IOException;
import org.eclipse.core.resources.IProject;
import org.eclipse.core.runtime.Platform;
import org.eclipse.ui.IStartup;

public final class Bridge implements IStartup {
    @Override public void earlyStartup() {
        if (Platform.getBundle("org.eclipse.egit.core") != null && Platform.getBundle("org.eclipse.jgit") != null)
            CorePlugin.get().subscribe(Bridge::refresh);
    }
    private static void refresh(IProject project) {
        org.eclipse.egit.core.project.RepositoryMapping mapping = org.eclipse.egit.core.project.RepositoryMapping.getMapping(project);
        if (mapping == null) return;
        try {
            org.eclipse.jgit.lib.Repository repository = mapping.getRepository();
            repository.scanForRepoChanges();
            repository.notifyIndexChanged(false);
        } catch (IOException e) { CorePlugin.log(e); }
    }
}
