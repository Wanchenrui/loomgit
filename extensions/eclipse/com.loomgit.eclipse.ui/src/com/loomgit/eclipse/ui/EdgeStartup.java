package com.loomgit.eclipse.ui;

import java.util.concurrent.atomic.AtomicBoolean;
import org.eclipse.core.runtime.Platform;
import org.eclipse.swt.SWT;
import org.eclipse.swt.SWTError;
import org.eclipse.swt.browser.Browser;
import org.eclipse.swt.widgets.*;

/** SWT 3.125 starts WebView2 synchronously in Browser's constructor on Windows.
 * Keep the first controller alive on its own SWT thread until the real view attaches. */
final class EdgeStartup {
    private static int live;
    private static final Object startup = new Object();

    static boolean required() {
        return live == 0 && Platform.OS_WIN32.equals(Platform.getOS()) &&
            Platform.getProduct() != null && Platform.getProduct().getId().startsWith("com.renesas.") &&
            Platform.getBundle("org.eclipse.swt").getVersion().getMinor() == 125;
    }

    static void attached(Browser browser) {
        live++;
        browser.addDisposeListener(e -> live--);
    }

    static void prepare(Composite pane, Runnable open, Runnable fallback) {
        Display main = pane.getDisplay();
        Label loading = new Label(pane, SWT.CENTER);
        loading.setText("正在启动本地 WebView2");
        AtomicBoolean cancelled = new AtomicBoolean();
        loading.addDisposeListener(e -> cancelled.set(true));
        Thread worker = new Thread(() -> {
            synchronized (startup) {
                if (cancelled.get()) return;
                Display display = null;
                try {
                    display = new Display();
                    Shell shell = new Shell(display, SWT.NO_TRIM);
                    new Browser(shell, SWT.EDGE);
                    if (cancelled.get()) return;
                    Display owner = display;
                    main.asyncExec(() -> {
                        try {
                            if (!loading.isDisposed()) open.run();
                        } finally {
                            if (!loading.isDisposed()) loading.dispose();
                            if (!pane.isDisposed()) pane.layout(true, true);
                            if (!owner.isDisposed()) owner.wake();
                        }
                    });
                    // Pump WebView2 callbacks until the editor creates its own controller.
                    while (!cancelled.get() && !main.isDisposed()) {
                        if (!display.readAndDispatch()) {
                            display.timerExec(200, () -> {});
                            display.sleep();
                        }
                    }
                } catch (SWTError | RuntimeException failure) {
                    if (!main.isDisposed()) main.asyncExec(() -> {
                        if (loading.isDisposed()) return;
                        loading.dispose();
                        fallback.run();
                        pane.layout(true, true);
                    });
                } finally {
                    if (display != null && !display.isDisposed()) display.dispose();
                }
            }
        }, "LoomGit WebView2 startup");
        worker.setDaemon(true);
        worker.start();
    }
}
