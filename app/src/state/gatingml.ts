import type { GatingMlExported, GatingMlImported } from "../engine/types";
import type { Store } from "./store";

const XML_FILTER = [{ name: "Gating-ML 2.0", extensions: ["xml"] }];

const stem = (name: string) => name.replace(/\.fcs$/i, "");
const plural = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** Asks where to save, and writes the gating tree of the sample in focus as Gating-ML 2.0. */
export async function exportGatingMl(store: Store): Promise<void> {
  const { focus, samples } = store.get();
  if (focus === null) return;
  const name = samples.find((sample) => sample.id === focus)?.name ?? "Sample";
  let path = await store.host.pickSavePath({
    title: "Export gates as Gating-ML",
    defaultName: `${stem(name)} gates.xml`,
    filters: XML_FILTER,
  });
  if (path === null) return;
  if (!/\.[^\\/.]+$/.test(path)) path += ".xml";
  await store.perform("Exporting Gating-ML", async () => {
    const report = await store.host.call<GatingMlExported>("gatingml.export", { sample: focus, path });
    const left = report.left_out.length;
    store.toast(
      "info",
      `Exported ${plural(report.populations, "population", "populations")} of ${name} as Gating-ML${left === 0 ? "" : `; ${plural(left, "population was", "populations were")} left out`}.`,
      [report.path, ...report.left_out, ...report.notes],
    );
  });
}

/**
 * Asks for a Gating-ML 2.0 file and adds its gates to the selected samples
 * (the sample in focus when none is selected), as one step of undo.
 */
export async function importGatingMl(store: Store): Promise<void> {
  const { focus, selected } = store.get();
  const targets = selected.size > 0 ? [...selected] : focus === null ? [] : [focus];
  if (targets.length === 0) return;
  const picked = await store.host.pickFiles({ title: "Import Gating-ML gates", filters: XML_FILTER, multiple: false });
  const path = picked?.[0];
  if (path === undefined) return;
  const report = await store.command<GatingMlImported>("gatingml.import", { path, samples: targets });
  if (report === null) return;
  const left = report.left_out.length;
  store.toast(
    "info",
    `Added ${plural(report.populations, "population", "populations")} to ${plural(targets.length, "sample", "samples")}${left === 0 ? "" : `; ${plural(left, "gate was", "gates were")} left out`}.`,
    [...report.left_out, ...report.notes],
  );
}
