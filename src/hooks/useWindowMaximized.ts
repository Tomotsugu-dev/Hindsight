import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

export function useWindowMaximized() {
  const [isMaximized, setIsMaximized] = useState(false);

  useEffect(() => {
    const appWindow = getCurrentWindow();
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let revision = 0;

    const sync = async () => {
      const currentRevision = ++revision;
      try {
        const maximized = await appWindow.isMaximized();
        if (!disposed && currentRevision === revision) setIsMaximized(maximized);
      } catch (error) {
        if (!disposed) console.error("Failed to read window maximization", error);
      }
    };

    // Subscribe before reading so OS shortcuts and titlebar double-clicks stay in sync.
    void appWindow
      .onResized(() => {
        void sync();
      })
      .then(
        (stop) => {
          if (disposed) stop();
          else {
            unlisten = stop;
            void sync();
          }
        },
        (error: unknown) => {
          if (!disposed) {
            console.error("Failed to listen for window resizing", error);
            void sync();
          }
        },
      );

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return isMaximized;
}
