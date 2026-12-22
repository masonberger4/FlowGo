// The interface reaches everything outside the web view through a Host:
// the engine's commands, the system's file dialogs, files dropped on the
// window. There are two: the Tauri shell (the app) and the test host (a
// browser talking to crates/flowgo-app/examples/devhost.rs).

export interface FileFilter {
  name: string;
  extensions: string[];
}

/** A newer FlowGo than the one running. */
export interface Update {
  version: string;
  /** The size of its installer in bytes. */
  size: number;
}

export interface Host {
  /** Which host this is, for the few places that need to know. */
  readonly kind: "tauri" | "dev";
  /** Runs an engine command that answers in JSON. Rejects with an EngineError. */
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  /** Runs an engine command that answers with a frame of bytes. */
  frame(command: string, args?: Record<string, unknown>): Promise<ArrayBuffer>;
  /** Asks for files to open. Null when the person cancels. */
  pickFiles(options: { title: string; filters: FileFilter[]; multiple: boolean }): Promise<string[] | null>;
  /** Asks for a folder. Null when the person cancels. */
  pickFolder(options: { title: string }): Promise<string | null>;
  /** Asks where to save a new file. Null when the person cancels. */
  pickSavePath(options: { title: string; defaultName: string; filters: FileFilter[] }): Promise<string | null>;
  /** Shows a file in the system's file manager. */
  showInFolder(path: string): Promise<void>;
  /** Calls back with the paths of files and folders dropped on the window. */
  onDrop(handler: (paths: string[]) => void, onHover: (over: boolean) => void): () => void;
  /** Sets the window's title. */
  setTitle(title: string): void;
  /**
   * Calls back when the person closes the window. The window closes when
   * the handler answers true and stays open when it answers false.
   */
  onCloseRequested(handler: () => Promise<boolean>): () => void;
  /** Closes the window without asking again. */
  closeWindow(): void;
  /** Looks for a newer FlowGo. Null when this is the latest. */
  checkForUpdate(): Promise<Update | null>;
  /** Downloads the version last found, and says how many bytes have arrived. */
  downloadUpdate(onProgress: (received: number) => void): Promise<void>;
  /** Starts the downloaded installer, which closes FlowGo and starts the new version. */
  installUpdate(): Promise<void>;
}
