import { expect, it } from "vitest";
import type { Host } from "../src/host";
import { Store } from "../src/state/store";

it("offers a moved gate to other samples, unless an undo was done before the edit had finished", async () => {
  let revision = 0;
  let edited = false;
  let hold: Promise<void> | null = null;
  const host = {
    setTitle: () => {},
    call: async (command: string) => {
      if (command === "samples.list") {
        // Only the edit's own reading of the samples is slow.
        const wait = edited ? hold : null;
        edited = false;
        await wait;
        return [{ id: 1, name: "A01" }];
      }
      if (command === "gates.edit" || command === "history.undo") {
        edited = command === "gates.edit";
        const open = new Store({} as Host).get().workspace;
        return { ids: [], state: { ...open, open: true, path: "w", revision: ++revision } };
      }
      return { populations: [] };
    },
  } as unknown as Host;
  const store = new Store(host);
  const internals = store as unknown as { set(patch: object): void };
  internals.set({ focus: 1, workspace: { ...store.get().workspace, open: true, path: "w" }, samples: [{ id: 1 }] });
  const move = () => store.editGates([{ id: 5, gate: { type: "range", x: 0, range: { min: 1, max: 2 } } as never }], true);

  await move();
  expect(store.get().moved).toEqual({ sample: 1, name: "A gate" });
  await store.undo();
  expect(store.get().moved).toBeNull();

  let release = (): void => {};
  hold = new Promise((done) => (release = done));
  const edit = move();
  await store.undo();
  release();
  await edit;
  expect(store.get().moved).toBeNull();
});
