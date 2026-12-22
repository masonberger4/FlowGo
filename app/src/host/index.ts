import { devHost } from "./dev";
import type { Host } from "./host";
import { tauriHost } from "./tauri";

export type { FileFilter, Host, Update } from "./host";

/** The host for where the interface is running. */
export function currentHost(): Host {
  return "__TAURI_INTERNALS__" in window ? tauriHost() : devHost();
}
