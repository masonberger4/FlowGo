import type { TemplateApplied, TemplateCounts, TemplateSaved } from "../engine/types";
import type { Store } from "./store";

const plural = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

function extensions(store: Store) {
  const info = store.get().info;
  return { template: info?.template_extension ?? "flowgot", workspace: info?.workspace_extension ?? "flowgo" };
}

function withExtension(path: string, extension: string): string {
  return path.toLowerCase().endsWith(`.${extension}`) ? path : `${path}.${extension}`;
}

function describe(counts: TemplateCounts): string {
  const parts = [plural(counts.groups, "group", "groups"), plural(counts.populations, "gate", "gates")];
  if (counts.matrices > 0) parts.push(plural(counts.matrices, "matrix", "matrices"));
  if (counts.derived > 0) parts.push(plural(counts.derived, "derived parameter", "derived parameters"));
  if (counts.layouts > 0) parts.push(plural(counts.layouts, "layout", "layouts"));
  return parts.join(", ");
}

/**
 * Asks where to save, and writes the open workspace's groups with their
 * gates, the matrices, the derived parameters and the layouts as a template, without
 * the samples. FlowJo's "Save as Template".
 */
export async function saveTemplate(store: Store): Promise<void> {
  const { workspace } = store.get();
  if (!workspace.open) return;
  const ext = extensions(store);
  let path = await store.host.pickSavePath({
    title: "Save as template",
    defaultName: `${workspace.name ?? "Untitled"} template.${ext.template}`,
    filters: [{ name: "FlowGo template", extensions: [ext.template] }],
  });
  if (path === null) return;
  path = withExtension(path, ext.template);
  await store.perform("Saving the template", async () => {
    const report = await store.host.call<TemplateSaved>("templates.save", { path });
    store.toast("info", `Saved a template with ${describe(report.counts)}.`, [report.path]);
  });
}

/**
 * Asks for a template (or any workspace) and where to put the new
 * workspace, then opens it. Samples added to it join the template's
 * groups and get their gates.
 */
export async function newFromTemplate(store: Store): Promise<void> {
  const ext = extensions(store);
  const picked = await store.host.pickFiles({
    title: "New workspace from template",
    filters: [{ name: "FlowGo template or workspace", extensions: [ext.template, ext.workspace] }],
    multiple: false,
  });
  const template = picked?.[0];
  if (template === undefined) return;
  let path = await store.host.pickSavePath({
    title: "Save the new workspace",
    defaultName: `Untitled.${ext.workspace}`,
    filters: [{ name: "FlowGo workspace", extensions: [ext.workspace] }],
  });
  if (path === null) return;
  path = withExtension(path, ext.workspace);
  await store.perform("Starting from the template", async () => {
    const report = await store.host.call<TemplateApplied>("templates.create", { template, path });
    await store.adopt(report.state);
    store.toast("info", `New workspace with ${describe(report.counts)} from the template. Add samples to fill its groups.`);
  });
}
