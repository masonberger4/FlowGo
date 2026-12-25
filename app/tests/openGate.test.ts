import { expect, it } from "vitest";
import type { Host } from "../src/host";
import { Store } from "../src/state/store";

const rows = ["FSC-A", "SSC-A", "PE-A"].map((name, index) => ({ index, name }));

it.each(["tree", "parameters"])("shows the gate of another sample, whichever comes first: the %s", async (first) => {
  let answer = (_: object): void => {};
  const host = { setTitle: () => {}, call: () => new Promise((done) => (answer = done)) } as unknown as Host;
  const store = new Store(host);
  const internals = store as unknown as { set(patch: object): void };
  internals.set({ focus: 1, samples: [1, 2].map((id) => ({ id, panel: "p" })) });
  const gate = { type: "rectangle", x: 2, y: 1 };
  const tree = { sample: 2, populations: [{ id: 7, name: "Cells", parent: null }, { id: 8, name: "Live", parent: 7, gate }] };

  store.openGate(2, 8, [1, 2]);
  if (first === "parameters") store.plotted(2, rows);
  answer(tree);
  await new Promise((done) => setTimeout(done));
  if (first === "tree") store.plotted(2, rows);

  expect(store.get()).toMatchObject({ focus: 2, picked: 8, view: 7 });
  expect(store.get().plot.axes).toEqual({ p: ["PE-A", "SSC-A"] });

  // It is shown once: what is picked afterwards stays.
  store.showGate(null);
  store.plotted(2, rows);
  expect(store.get().picked).toBeNull();
});
