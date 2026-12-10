import type { ExportedEvents } from "../engine/types";
import type { Store } from "./store";

/** What to export: a population of `sample` (null for every event), from it alone or from `samples`. */
export interface EventExport {
  sample: number;
  sampleName: string;
  population: number | null;
  populationName: string;
  format: "fcs" | "csv";
  /** Other samples, each with the population of the same path of names. */
  samples?: number[];
  /** One file for every sample, with a SampleID parameter. */
  concatenate?: boolean;
}

const stem = (name: string) => name.replace(/\.fcs$/i, "");

/**
 * Asks where to save, and writes the events of a population as FCS or CSV:
 * one file for one sample or a concatenation, a folder of files otherwise.
 */
export async function exportEvents(store: Store, options: EventExport): Promise<void> {
  const { format, samples, concatenate = false } = options;
  const many = samples !== undefined && samples.length > 1;
  const kind = format === "fcs" ? "FCS" : "CSV";
  const path =
    many && !concatenate
      ? await store.host.pickFolder({ title: `Export ${options.populationName} of each sample as ${kind} files into this folder` })
      : await store.host.pickSavePath({
          title: `Export ${options.populationName} as ${kind}`,
          defaultName: `${many ? "Concatenated" : stem(options.sampleName)}_${options.populationName}.${format}`,
          filters: [{ name: format === "fcs" ? "FCS file" : "CSV file", extensions: [format] }],
        });
  if (path === null) return;
  await store.perform(`Exporting ${options.populationName}`, async () => {
    const report = await store.host.call<ExportedEvents>("events.export", {
      sample: options.sample,
      population: options.population,
      samples,
      format,
      concatenate,
      path,
    });
    const events = report.files.reduce((sum, file) => sum + file.events, 0);
    const files = report.files.length;
    store.toast(
      "info",
      `Exported ${events.toLocaleString("en-US")} events of ${options.populationName} to ${files === 1 ? "one file" : `${files} files`}.`,
      [...report.files.map((file) => file.path), ...report.warnings],
    );
  });
}
