import { expect, it } from "vitest";
import type { Host } from "../src/host";
import { EditQueue } from "../src/state/editQueue";
import { Store } from "../src/state/store";

it("sends an undo only after the edits before it are stored", async () => {
  const calls: string[] = [];
  const host = {
    call: (command: string) => {
      calls.push(command);
      return Promise.resolve({ state: new Store({} as Host).get().workspace });
    },
  } as unknown as Host;
  const store = new Store(host);
  const edits = new EditQueue(store);
  let stored = (): void => {};
  const edit = edits.add(() => new Promise<void>((done) => (stored = done)).then(() => void calls.push("edit stored")));
  const undone = store.undo();
  await new Promise((done) => setTimeout(done, 20));
  expect(calls).toEqual([]);
  stored();
  await Promise.all([edit, undone]);
  expect(calls.slice(0, 2)).toEqual(["edit stored", "history.undo"]);
});
