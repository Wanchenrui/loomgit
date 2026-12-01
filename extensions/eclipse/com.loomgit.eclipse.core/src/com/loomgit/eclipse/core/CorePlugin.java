package com.loomgit.eclipse.core;

import java.nio.file.Path;
import java.nio.file.Files;
import java.util.Set;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.Consumer;
import org.eclipse.core.resources.*;
import org.eclipse.core.runtime.*;
import org.osgi.framework.BundleContext;

public final class CorePlugin extends Plugin {
    private static CorePlugin instance;
    private final Set<Daemon> processes = ConcurrentHashMap.newKeySet();
    private final Map<Path, Set<Path>> dirty = new ConcurrentHashMap<>();
    private final CopyOnWriteArrayList<Consumer<IProject>> listeners = new CopyOnWriteArrayList<>();

    @Override public void start(BundleContext context) throws Exception {
        super.start(context);
        instance = this;
    }
    @Override public void stop(BundleContext context) throws Exception {
        for (Daemon process : processes) process.close();
        listeners.clear();
        instance = null;
        super.stop(context);
    }
    public static CorePlugin get() { return instance; }
    void opened(Daemon process) { processes.add(process); }
    void closed(Daemon process) { processes.remove(process); }
    public static void log(Throwable e) {
        if (instance != null) instance.getLog().log(new Status(IStatus.ERROR, "com.loomgit.eclipse.core", e.toString(), e));
    }
    public void subscribe(Consumer<IProject> listener) { listeners.addIfAbsent(listener); }
    public void unsubscribe(Consumer<IProject> listener) { listeners.remove(listener); }
    public static Path repository(Path item) {
        for (Path path = item.toAbsolutePath().normalize(); path != null; path = path.getParent())
            if (Files.exists(path.resolve(".git"))) return path;
        return null;
    }
    public boolean dirty(IResource file) {
        if (file.getLocation() == null) return false;
        Path target = file.getLocation().toFile().toPath();
        return dirty.values().stream().anyMatch(paths -> paths.contains(target));
    }
    public void status(Path repo, Set<Path> files) { dirty.put(repo, Set.copyOf(files)); }
    public void refresh(Path repo) {
        WorkspaceJob job = new WorkspaceJob("LoomGit · refresh projects") {
            @Override public IStatus runInWorkspace(IProgressMonitor monitor) throws CoreException {
                for (IProject p : ResourcesPlugin.getWorkspace().getRoot().getProjects()) {
                    if (!p.isAccessible() || p.getLocation() == null) continue;
                    Path project = p.getLocation().toFile().toPath();
                    if (!project.startsWith(repo) && !repo.startsWith(project)) continue;
                    p.refreshLocal(IResource.DEPTH_INFINITE, monitor);
                    for (Consumer<IProject> listener : listeners) listener.accept(p);
                }
                return Status.OK_STATUS;
            }
        };
        job.setSystem(true);
        job.schedule();
    }
}
