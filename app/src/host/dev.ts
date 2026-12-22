import type { Host, Update } from "./host";

/** What the test host hangs on the window for the browser tests. */
interface DevWindow {
  flowgoRequestClose?: () => Promise<void>;
  flowgoClosed?: boolean;
  flowgoShownFile?: string;
  /** The update the browser tests publish, and what they learn of it. */
  flowgoUpdate?: Update | "offline";
  flowgoDownload?: (onProgress: (received: number) => void) => Promise<void>;
  flowgoInstalled?: boolean;
}

async function post(command: string, args: Record<string, unknown> | undefined): Promise<Response> {
  const response = await fetch("/api/call", {
    method: "POST",
    headers: { "content-type": "application/json", "x-flowgo-dev": "1" },
    body: JSON.stringify({ command, args: args ?? {} }),
  });
  if (!response.ok) throw new Error(`The test host answered ${response.status}.`);
  return response;
}

async function fail(response: Response): Promise<never> {
  const reply = (await response.json()) as { error?: unknown };
  throw reply.error ?? new Error("The test host sent an error without a reason.");
}

/**
 * The host used in a browser, against the test host. There are no system
 * dialogs in a browser, so paths are typed into a prompt, which the browser
 * tests answer.
 */
export function devHost(): Host {
  return {
    kind: "dev",
    async call<T>(command: string, args?: Record<string, unknown>) {
      const response = await post(command, args);
      const reply = (await response.json()) as { ok: boolean; value?: T; error?: unknown };
      if (!reply.ok) throw reply.error ?? new Error("The test host sent an error without a reason.");
      return reply.value as T;
    },
    async frame(command, args) {
      const response = await post(command, args);
      const type = response.headers.get("content-type") ?? "";
      if (!type.startsWith("application/octet-stream")) return fail(response);
      return response.arrayBuffer();
    },
    async pickFiles({ title }) {
      const answer = window.prompt(`${title}\n(one path per line, or separated by ;)`);
      const paths = (answer ?? "")
        .split(/[;\n]/)
        .map((path) => path.trim())
        .filter(Boolean);
      return paths.length > 0 ? paths : null;
    },
    async pickFolder({ title }) {
      return window.prompt(title)?.trim() || null;
    },
    async pickSavePath({ title, defaultName }) {
      return window.prompt(title, defaultName)?.trim() || null;
    },
    // A browser has no file manager, so the browser tests read the path here.
    async showInFolder(path) {
      (window as unknown as DevWindow).flowgoShownFile = path;
    },
    onDrop() {
      return () => {};
    },
    setTitle(title) {
      document.title = title;
    },
    // A browser tab cannot be kept open with a dialog of FlowGo's own, so
    // the browser tests close the "window" through these two hooks.
    onCloseRequested(handler) {
      const hooks = window as unknown as DevWindow;
      hooks.flowgoRequestClose = async () => {
        if (await handler()) hooks.flowgoClosed = true;
      };
      return () => {
        delete hooks.flowgoRequestClose;
      };
    },
    closeWindow() {
      (window as unknown as DevWindow).flowgoClosed = true;
    },
    // The test host cannot be updated, so there is only what a test sets up.
    async checkForUpdate() {
      const update = (window as unknown as DevWindow).flowgoUpdate;
      if (update === "offline") throw new Error("FlowGo's download page could not be reached.");
      return update ?? null;
    },
    async downloadUpdate(onProgress) {
      await (window as unknown as DevWindow).flowgoDownload?.(onProgress);
    },
    async installUpdate() {
      (window as unknown as DevWindow).flowgoInstalled = true;
    },
  };
}
