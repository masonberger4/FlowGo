import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";
import type { Host, Update } from "./host";

/** The host inside the app: the Tauri shell (app/src-tauri). */
export function tauriHost(): Host {
  return {
    kind: "tauri",
    call<T>(command: string, args?: Record<string, unknown>) {
      return invoke<T>("engine", { command, args: args ?? {} });
    },
    async frame(command, args) {
      const reply = await invoke<ArrayBuffer>("engine", { command, args: args ?? {} });
      if (!(reply instanceof ArrayBuffer)) throw new Error(`${command} did not answer with a frame.`);
      return reply;
    },
    async pickFiles({ title, filters, multiple }) {
      const picked = await open({ title, filters, multiple, directory: false });
      if (picked === null) return null;
      return Array.isArray(picked) ? picked : [picked];
    },
    async pickFolder({ title }) {
      return open({ title, directory: true, multiple: false });
    },
    async pickSavePath({ title, defaultName, filters }) {
      return save({ title, defaultPath: defaultName, filters });
    },
    showInFolder(path) {
      return invoke<void>("show_in_folder", { path });
    },
    onDrop(handler, onHover) {
      const stop = getCurrentWebview().onDragDropEvent((event) => {
        const drop = event.payload;
        if (drop.type === "enter" || drop.type === "over") onHover(true);
        else onHover(false);
        if (drop.type === "drop" && drop.paths.length > 0) handler(drop.paths);
      });
      return () => {
        void stop.then((unlisten) => unlisten());
      };
    },
    setTitle(title) {
      void getCurrentWindow().setTitle(title);
    },
    onCloseRequested(handler) {
      const stop = getCurrentWindow().onCloseRequested(async (event) => {
        if (!(await handler())) event.preventDefault();
      });
      return () => {
        void stop.then((unlisten) => unlisten());
      };
    },
    closeWindow() {
      void getCurrentWindow().destroy();
    },
    checkForUpdate() {
      return invoke<Update | null>("update_check");
    },
    downloadUpdate(onProgress) {
      return invoke<void>("update_download", { progress: new Channel<number>(onProgress) });
    },
    installUpdate() {
      return invoke<void>("update_install");
    },
  };
}
