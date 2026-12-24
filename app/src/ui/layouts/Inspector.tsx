import { useEffect, useState } from "react";
import type { PopulationRow, ScaleRow, TreeReply } from "../../engine/types";
import { leastTextBox, textBox, withLayers, type Layer, type LayoutStore, type PlotItem, type TextItem } from "../../state/layouts";
import { useAppState } from "../../state/store";
import { CloseIcon } from "../icons";
import { Draft } from "./Draft";
import { DownIcon, UpIcon } from "./icons";

/** A population's name with the names above it, such as `Cells / Singlets`. */
function pathOf(rows: readonly PopulationRow[], row: PopulationRow): string {
  const names = [row.name];
  let parent = row.parent;
  // The guard is for a tree that loops, which the engine never sends.
  for (let guard = 0; parent !== null && guard < 64; guard++) {
    const above = rows.find((other) => other.id === parent);
    if (!above) break;
    names.unshift(above.name);
    parent = above.parent;
  }
  return names.join(" / ");
}

const number = (text: string): number | null => {
  const value = Number(text);
  return text.trim() !== "" && Number.isFinite(value) ? value : null;
};

/** What the picked plot shows: its parameters, its y axis, its legend and its layers. */
export function PlotInspector({ layouts, plot }: { layouts: LayoutStore; plot: PlotItem }) {
  const { samples, selected, workspace } = useAppState();
  const [parameters, setParameters] = useState<ScaleRow[]>([]);
  const [trees, setTrees] = useState<ReadonlyMap<number, TreeReply>>(new Map());

  // The parameters on offer are those of the first layer's sample.
  const first = plot.layers[0]?.sample ?? samples[0]?.id ?? null;
  useEffect(() => {
    let stale = false;
    if (first === null) {
      setParameters([]);
      return;
    }
    void layouts.parameters(first).then((rows) => {
      if (!stale) setParameters(rows);
    });
    return () => {
      stale = true;
    };
  }, [layouts, first, workspace.revision]);

  const layerSamples = [...new Set(plot.layers.map((layer) => layer.sample))].sort((a, b) => a - b).join(",");
  useEffect(() => {
    let stale = false;
    const ids = layerSamples === "" ? [] : layerSamples.split(",").map(Number);
    void Promise.all(ids.map((id) => layouts.populations(id))).then((replies) => {
      if (stale) return;
      const next = new Map<number, TreeReply>();
      for (const reply of replies) {
        if (reply) next.set(reply.sample, reply);
      }
      setTrees(next);
    });
    return () => {
      stale = true;
    };
  }, [layouts, layerSamples, workspace.revision]);

  const change = (patch: Partial<PlotItem>, label: string) => void layouts.changeItem({ ...plot, ...patch }, label);
  const setLayers = (layers: Layer[], label: string) => change({ layers }, label);
  const setLayer = (index: number, patch: Partial<Layer>, label: string) =>
    setLayers(plot.layers.map((layer, at) => (at === index ? { ...layer, ...patch } : layer)), label);
  const swap = (index: number, other: number) => {
    const layers = plot.layers.map((layer, at) => (at === index ? plot.layers[other] : at === other ? plot.layers[index] : layer));
    setLayers(layers.filter((layer) => layer !== undefined), "Reorder layers of layout plot");
  };

  // A parameter the first sample lacks is still offered, so the plot's own choice is always in the list.
  const names = parameters.map((row) => row.name);
  const offered = (current: string | null | undefined) => (current && !names.includes(current) ? [current, ...names] : names);
  const labelOf = (name: string) => {
    const row = parameters.find((entry) => entry.name === name);
    return row?.label ? `${name} :: ${row.label}` : name;
  };
  const picked = samples.filter((row) => selected.has(row.id));
  const histogram = !plot.y_param;

  return (
    <section className="layout-inspector" aria-label="Plot settings">
      <div className="panel-head">
        <h2>Plot</h2>
      </div>
      <div className="layout-fields">
        <label>
          <span>X axis</span>
          <select
            aria-label="X axis parameter"
            value={plot.x_param}
            onChange={(event) => change({ x_param: event.target.value }, "Change x axis of layout plot")}
          >
            {offered(plot.x_param).map((name) => (
              <option key={name} value={name}>
                {labelOf(name)}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span>Y axis</span>
          <select
            aria-label="Y axis parameter"
            value={plot.y_param ?? ""}
            onChange={(event) => change({ y_param: event.target.value === "" ? null : event.target.value }, "Change y axis of layout plot")}
          >
            <option value="">Histogram</option>
            {offered(plot.y_param).map((name) => (
              <option key={name} value={name}>
                {labelOf(name)}
              </option>
            ))}
          </select>
        </label>
        {histogram && (
          <label>
            <span>Height</span>
            <select
              aria-label="Histogram height"
              value={plot.y_mode}
              onChange={(event) => change({ y_mode: event.target.value === "modal" ? "modal" : "count" }, "Change y axis of layout plot")}
            >
              <option value="count">Count</option>
              <option value="modal">Normalized to mode</option>
            </select>
          </label>
        )}
        <label className="layout-check">
          <input type="checkbox" checked={plot.legend} onChange={(event) => change({ legend: event.target.checked }, event.target.checked ? "Show legend of layout plot" : "Hide legend of layout plot")} />
          <span>Show the legend</span>
        </label>
        <label className="layout-check" title="The gates drawn out of the population shown, on these parameters, with their percent of it as in the gating tree.">
          <input type="checkbox" checked={plot.gates === true} onChange={(event) => change({ gates: event.target.checked }, event.target.checked ? "Show gates of layout plot" : "Hide gates of layout plot")} />
          <span>Show gates and percentages</span>
        </label>
        <div className="layout-box-fields">
          {(["x", "y", "width", "height"] as const).map((field) => (
            <label key={field}>
              <span>{field === "width" ? "W" : field === "height" ? "H" : field.toUpperCase()}</span>
              <Draft
                type="number"
                label={`Plot ${field} in points`}
                value={String(plot[field])}
                step={1}
                onCommit={(text) => {
                  const value = number(text);
                  if (value !== null) change({ [field]: value }, field === "x" || field === "y" ? "Move plot on layout" : "Resize plot on layout");
                }}
              />
            </label>
          ))}
        </div>
      </div>

      <div className="panel-head">
        <h2>Layers</h2>
        <span className="layout-count">{plot.layers.length}</span>
      </div>
      {!histogram && plot.layers.length > 1 && <p className="layout-hint">A plot of two parameters shows its first layer.</p>}
      <ol className="layout-layers" aria-label="Layers">
        {plot.layers.map((layer, index) => {
          const sample = samples.find((row) => row.id === layer.sample);
          const tree = trees.get(layer.sample);
          const rows = tree?.populations ?? [];
          const known = layer.population == null || rows.some((row) => row.id === layer.population);
          return (
            // Layers have no ids of their own, and the same sample may be there twice.
            <li key={`${index}-${layer.sample}`} className="layout-layer">
              <div className="layout-layer-row">
                <Draft type="color" className="layout-swatch" label={`Colour of layer ${index + 1}`} value={layer.color} onCommit={(color) => setLayer(index, { color }, "Change layer colour")} />
                <span className="layout-layer-name clip" title={sample?.name}>
                  {sample?.name ?? "A sample that was removed"}
                </span>
                <button type="button" className="icon-button" title="Move up" aria-label={`Move layer ${index + 1} up`} disabled={index === 0} onClick={() => swap(index, index - 1)}>
                  <UpIcon />
                </button>
                <button type="button" className="icon-button" title="Move down" aria-label={`Move layer ${index + 1} down`} disabled={index === plot.layers.length - 1} onClick={() => swap(index, index + 1)}>
                  <DownIcon />
                </button>
                <button type="button" className="icon-button" title="Remove this layer" aria-label={`Remove layer ${index + 1}`} onClick={() => setLayers(plot.layers.filter((_, at) => at !== index), "Remove layer from layout plot")}>
                  <CloseIcon />
                </button>
              </div>
              <div className="layout-layer-row">
                <select
                  aria-label={`Population of layer ${index + 1}`}
                  value={layer.population ?? ""}
                  onChange={(event) => setLayer(index, { population: event.target.value === "" ? null : Number(event.target.value) }, "Change layer population")}
                >
                  <option value="">All events</option>
                  {!known && <option value={layer.population ?? ""}>A population that was removed</option>}
                  {rows.map((row) => (
                    <option key={row.id} value={row.id}>
                      {pathOf(rows, row)}
                    </option>
                  ))}
                </select>
                <Draft
                  label={`Legend text of layer ${index + 1}`}
                  placeholder="Legend text"
                  value={layer.label ?? ""}
                  onCommit={(text) => setLayer(index, { label: text.trim() === "" ? null : text.trim() }, "Change layer legend text")}
                />
              </div>
              <label className="layout-layer-control" title="A control keeps its own sample when the layout is repeated over a group.">
                <input
                  type="checkbox"
                  aria-label={`Layer ${index + 1} is a control`}
                  checked={layer.control === true}
                  onChange={(event) => setLayer(index, { control: event.target.checked }, event.target.checked ? "Make layer a control" : "Make layer follow the batch")}
                />
                <span>Control (same in every page of a batch)</span>
              </label>
            </li>
          );
        })}
      </ol>
      <div className="layout-add">
        <select
          aria-label="Add a layer"
          value=""
          onChange={(event) => {
            if (event.target.value !== "") setLayers(withLayers(plot.layers, [Number(event.target.value)]), "Add layer to layout plot");
          }}
        >
          <option value="">Add a sample as a layer…</option>
          {samples.map((row) => (
            <option key={row.id} value={row.id}>
              {row.name}
            </option>
          ))}
        </select>
        {picked.length > 1 && (
          <button
            type="button"
            className="button"
            title="Add every sample selected in the sample list"
            onClick={() => setLayers(withLayers(plot.layers, picked.map((row) => row.id)), "Add layers to layout plot")}
          >
            Add the {picked.length} selected samples
          </button>
        )}
      </div>
      <button type="button" className="button layout-remove" onClick={() => void layouts.removeItem(plot.id)}>
        Remove this plot
      </button>
    </section>
  );
}

/** The picked text: what it says, how large and in which colour, and its box. */
export function TextInspector({ layouts, text }: { layouts: LayoutStore; text: TextItem }) {
  // The box as it is drawn, and the least its words need: it cannot be made smaller, as in FlowJo.
  const drawn = { x: text.x, y: text.y, ...textBox(text) };
  const least = leastTextBox(text);
  const wide = Math.ceil(least[0]);
  const tall = Math.ceil(least[1]);
  // A side the words made larger is shown in whole points.
  const shown = (field: "x" | "y" | "width" | "height") => String(drawn[field] === text[field] ? drawn[field] : Math.ceil(drawn[field]));
  return (
    <section className="layout-inspector" aria-label="Text settings">
      <div className="panel-head">
        <h2>Text</h2>
      </div>
      <div className="layout-fields">
        <label>
          <span>Text</span>
          <Draft
            label="Text"
            className="layout-text-words"
            lines={3}
            value={text.text}
            onCommit={(value) => {
              if (value.trim() !== "") void layouts.changeItem({ ...text, text: value }, "Change text on layout");
            }}
          />
        </label>
        <label>
          <span>Size</span>
          <Draft
            type="number"
            label="Text size in points"
            value={String(text.size)}
            min={4}
            max={200}
            step={1}
            onCommit={(value) => {
              const size = number(value);
              if (size !== null && size > 0) void layouts.changeItem({ ...text, size }, "Change text size on layout");
            }}
          />
        </label>
        <label>
          <span>Colour</span>
          <Draft
            type="color"
            label="Text colour"
            value={text.color ?? "#000000"}
            onCommit={(color) => void layouts.changeItem({ ...text, color }, "Change text colour on layout")}
          />
        </label>
        <label className="layout-check">
          <input
            type="checkbox"
            checked={text.border != null}
            onChange={(event) =>
              void layouts.changeItem(
                { ...text, border: event.target.checked ? "#000000" : null },
                event.target.checked ? "Show line around text on layout" : "Hide line around text on layout",
              )
            }
          />
          <span>Line around the box</span>
        </label>
        {text.border != null && (
          <label>
            <span>Line</span>
            <Draft
              type="color"
              label="Colour of the line around the text"
              value={text.border}
              onCommit={(border) => void layouts.changeItem({ ...text, border }, "Change line around text on layout")}
            />
          </label>
        )}
        <div className="layout-box-fields">
          {(["x", "y", "width", "height"] as const).map((field) => (
            <label key={field}>
              <span>{field === "width" ? "W" : field === "height" ? "H" : field.toUpperCase()}</span>
              <Draft
                type="number"
                label={`Text ${field} in points`}
                value={shown(field)}
                step={1}
                onCommit={(entered) => {
                  const value = number(entered);
                  if (value === null) return;
                  if (field === "x" || field === "y") void layouts.changeItem({ ...text, [field]: value }, "Move text on layout");
                  else if (value > 0)
                    void layouts.changeItem({ ...text, [field]: Math.max(value, field === "width" ? wide : tall) }, "Resize text on layout");
                }}
              />
            </label>
          ))}
        </div>
        <p className="layout-hint">Each line stays on one line, as in FlowJo: the box grows to fit its words. Ctrl+Enter stores the text.</p>
      </div>
      <button type="button" className="button layout-remove" onClick={() => void layouts.removeItem(text.id)}>
        Remove this text
      </button>
    </section>
  );
}
