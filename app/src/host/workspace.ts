import type { Host } from "./host";

/**
 * The host with every command marked with the workspace on screen. An
 * assistant can open another workspace while the screen still shows the
 * one before, and sample ids start again in each. The engine refuses an
 * edit, an export or a look at a sample that was meant for another one.
 */
export function forWorkspace(host: Host, onScreen: () => string | null): Host {
  const mark = (args?: Record<string, unknown>) => {
    const path = onScreen();
    return path === null ? args : { ...args, $workspace: path };
  };
  return {
    ...host,
    call: (command, args) => host.call(command, mark(args)),
    frame: (command, args) => host.frame(command, mark(args)),
  };
}
