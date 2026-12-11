import { useEffect } from "react";
import "../../styles/cellcycle.css";
import "../../styles/embed.css";
import {
  chosenPlugin,
  embedStore,
  METHOD_TITLES,
  pickInputs,
  progressShare,
  runTitle,
  useEmbedState,
  type EmbedStore,
  type EmbedMethod,
  type EmbedSettings,
  type EmbedState,
} from "../../state/embed";
import { useAppState, useStore } from "../../state/store";
import { CloseIcon } from "../icons";

const METHODS: EmbedMethod[] = ["tsne", "umap", "flowsom", "plugin"];

/** A number box that only takes values in range. */
function NumberSetting(props: {
  label: string;
  value: number | null;
  min: number;
  max: number;
  step?: number;
  placeholder?: string;
  disabled: boolean;
  onChange: (value: number | null) => void;
}) {
  return (
    <label>
      {props.label}
      <input
        type="number"
        aria-label={props.label}
        min={props.min}
        max={props.max}
        step={props.step ?? 1}
        placeholder={props.placeholder}
        disabled={props.disabled}
        value={props.value ?? ""}
        onChange={(event) => {
          const text = event.target.value.trim();
          const value = Number(text);
          if (text === "" && props.placeholder !== undefined) props.onChange(null);
          else if (Number.isFinite(value) && value >= props.min && value <= props.max) props.onChange(value);
        }}
      />
    </label>
  );
}

/** The plugin picker and the chosen plugin's settings. */
function PluginSettings({ state, embed }: { state: EmbedState; embed: EmbedStore }) {
  const off = state.running;
  const plugins = state.plugins?.plugins ?? [];
  const plugin = chosenPlugin(state);
  if (plugins.length === 0) return <span className="em-none">No plugins installed</span>;
  return (
    <>
      <label>
        Plugin
        <select aria-label="Plugin" value={state.plugin ?? ""} disabled={off} onChange={(event) => embed.pickPlugin(event.target.value)}>
          {plugins.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
              {p.version ? ` ${p.version}` : ""}
            </option>
          ))}
        </select>
      </label>
      {plugin?.options.map((option) => {
        const label = option.label ?? option.name;
        const value = state.pluginOptions[option.name] ?? option.default;
        const set = (text: string) => embed.change({ pluginOptions: { ...state.pluginOptions, [option.name]: text } });
        return (
          <label key={option.name}>
            {label}
            {option.choices.length > 0 ? (
              <select aria-label={label} value={value} disabled={off} onChange={(event) => set(event.target.value)}>
                {option.choices.map((choice) => (
                  <option key={choice} value={choice}>
                    {choice}
                  </option>
                ))}
              </select>
            ) : (
              <input type="text" aria-label={label} value={value} disabled={off} onChange={(event) => set(event.target.value)} />
            )}
          </label>
        );
      })}
    </>
  );
}

function Settings({ state, change }: { state: EmbedState; change: (patch: Partial<EmbedSettings>) => void }) {
  const off = state.running;
  switch (state.method) {
    case "plugin":
      return null;
    case "tsne":
      return (
        <>
          <NumberSetting label="Iterations" value={state.iterations} min={300} max={3000} disabled={off} onChange={(v) => change({ iterations: v ?? 1000 })} />
          <NumberSetting label="Perplexity" value={state.perplexity} min={2} max={100} disabled={off} onChange={(v) => change({ perplexity: v ?? 30 })} />
          <label className="cc-check">
            <input type="checkbox" checked={state.optSne} disabled={off} onChange={(event) => change({ optSne: event.target.checked })} />
            opt-SNE
          </label>
        </>
      );
    case "umap":
      return (
        <>
          <NumberSetting label="Neighbors" value={state.neighbors} min={2} max={200} disabled={off} onChange={(v) => change({ neighbors: v ?? 15 })} />
          <NumberSetting label="Minimum distance" value={state.minDist} min={0} max={1} step={0.05} disabled={off} onChange={(v) => change({ minDist: v ?? 0.5 })} />
        </>
      );
    case "flowsom":
      return (
        <>
          <NumberSetting label="Grid width" value={state.xdim} min={2} max={100} disabled={off} onChange={(v) => change({ xdim: v ?? 10 })} />
          <NumberSetting label="Grid height" value={state.ydim} min={2} max={100} disabled={off} onChange={(v) => change({ ydim: v ?? 10 })} />
          <NumberSetting
            label="Metaclusters"
            value={state.metaclusters}
            min={2}
            max={state.xdim * state.ydim}
            disabled={off}
            onChange={(v) => change({ metaclusters: v ?? 10 })}
          />
        </>
      );
  }
}

function Progress({ state, cancel }: { state: EmbedState; cancel: () => void }) {
  const share = progressShare(state.status);
  const phase = state.status?.phase ?? "Starting";
  return (
    <div className="em-progress" role="status" aria-label="Run progress">
      <div className="em-track">
        <div
          className={share === null ? "em-fill em-unknown" : "em-fill"}
          style={share === null ? undefined : { width: `${(share * 100).toFixed(1)}%` }}
        />
      </div>
      <span>
        {phase}
        {share !== null && state.status ? ` ${state.status.step.toLocaleString("en-US")} of ${state.status.of.toLocaleString("en-US")}` : "…"}
      </span>
      <button type="button" className="button" onClick={cancel}>
        Stop
      </button>
    </div>
  );
}

/** t-SNE, UMAP, FlowSOM and plugins on a population, over the workbench. */
export function Embed() {
  const store = useStore();
  const embed = embedStore(store);
  const state = useEmbedState(embed);
  const { workspace } = useAppState();

  // Another workspace has other samples: the window starts over.
  useEffect(() => {
    embed.reset();
  }, [embed, workspace.path]);

  useEffect(() => {
    if (!state.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") embed.hide();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [embed, state.open]);

  if (!state.open) return null;
  const plugin = chosenPlugin(state);
  const isPlugin = state.method === "plugin";
  const title = isPlugin ? (plugin?.name ?? "Plugin") : METHOD_TITLES[state.method];
  const downsamples = state.method !== "flowsom";
  const eventsPlaceholder = isPlugin
    ? plugin?.default_events
      ? plugin.default_events.toLocaleString("en-US")
      : "All"
    : "20,000";
  const explain = isPlugin
    ? plugin
      ? `${plugin.description ? `${plugin.description} ` : ""}${plugin.name} runs in its own process on the chosen parameters of ${state.populationName}, ${plugin.values === "scaled" ? "on their plot scales" : "as compensated values"}, and adds ${plugin.outputs.map((o) => o.name).join(", ")} as parameters you can plot and gate. If it fails, FlowGo says why and carries on.`
      : `Plugins run in their own process. Put each plugin in its own folder, with a plugin.json, in ${state.plugins?.folder ?? "the plugins folder"}, then press Look again.`
    : downsamples
      ? `${title} maps the chosen parameters of ${state.populationName}, on their plot scales, onto new parameters you can plot and gate. Events beyond the limit are downsampled; events left out have no value.`
      : `FlowSOM clusters every event of ${state.populationName} on the chosen parameters, on their plot scales, and adds each event's metacluster and node as parameters you can plot and gate.`;

  return (
    <div className="fj-veil">
      <div className="fj-sheet em-sheet" role="dialog" aria-modal="true" aria-label="High-dimensional analysis">
        <header className="fj-head">
          <div className="fj-title">
            <span className="fj-kicker">{title}</span>
            <h2 title={`${state.sampleName} / ${state.populationName}`}>
              {state.populationName} <span className="cc-of">of {state.sampleName}</span>
            </h2>
          </div>
          <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={embed.hide}>
            <CloseIcon />
          </button>
        </header>

        <div className="cc-bar em-bar">
          <div className="em-methods" role="radiogroup" aria-label="Method">
            {METHODS.map((method) => (
              <label key={method} className={method === state.method ? "em-method em-on" : "em-method"}>
                <input
                  type="radio"
                  name="em-method"
                  value={method}
                  checked={method === state.method}
                  disabled={state.running}
                  onChange={() => {
                    embed.change({ method });
                    if (method === "plugin") embed.pickPlugin(state.plugin);
                  }}
                />
                {METHOD_TITLES[method]}
              </label>
            ))}
          </div>
          {isPlugin && <PluginSettings state={state} embed={embed} />}
          <Settings state={state} change={embed.change} />
          {downsamples && (
            <NumberSetting
              label="Events"
              value={state.events}
              min={50}
              max={1_000_000}
              placeholder={eventsPlaceholder}
              disabled={state.running}
              onChange={(v) => embed.change({ events: v })}
            />
          )}
          <NumberSetting label="Seed" value={state.seed} min={0} max={2 ** 31} disabled={state.running} onChange={(v) => embed.change({ seed: v ?? 1 })} />
        </div>

        <div className="em-body">
          <section className="em-inputs" aria-label="Parameters">
            <div className="em-inputs-head">
              <h3>Parameters</h3>
              <span>
                <button type="button" className="link-button" disabled={state.running} onClick={() => embed.choose(pickInputs(state.parameters))}>
                  Suggested
                </button>
                {" · "}
                <button type="button" className="link-button" disabled={state.running} onClick={() => embed.choose([])}>
                  None
                </button>
              </span>
            </div>
            <ul>
              {state.parameters.map((row) => (
                <li key={row.index}>
                  <label>
                    <input
                      type="checkbox"
                      checked={state.chosen.includes(row.index)}
                      disabled={state.running}
                      onChange={(event) => embed.toggle(row.index, event.target.checked)}
                    />
                    {row.label ? `${row.name} : ${row.label}` : row.name}
                  </label>
                </li>
              ))}
            </ul>
          </section>

          <section className="em-side">
            <p className="em-explain">{explain}</p>
            {isPlugin && (
              <p className="em-folder">
                Plugins folder: <code>{state.plugins?.folder ?? ""}</code>{" "}
                <button type="button" className="link-button" disabled={state.running} onClick={() => void embed.rescan()}>
                  Look again
                </button>
              </p>
            )}
            {isPlugin &&
              state.plugins?.broken.map((broken) => (
                <p key={broken.id} className="em-problem">
                  {broken.id}: {broken.problem}
                </p>
              ))}
            {state.running ? (
              <Progress state={state} cancel={() => void embed.cancel()} />
            ) : (
              <button type="button" className="button primary" disabled={state.chosen.length === 0 || (isPlugin && plugin === null)} onClick={() => void embed.run()}>
                Run {title} on {state.chosen.length} parameter{state.chosen.length === 1 ? "" : "s"}
              </button>
            )}
            {state.problem && <p className="em-problem" role="alert">{state.problem}</p>}
            {state.done && <p className="em-done">{state.done}</p>}

            <h3>Runs on this sample</h3>
            {state.runs.length === 0 ? (
              <p className="em-none">None yet.</p>
            ) : (
              <ul className="em-runs" aria-label="Runs on this sample">
                {state.runs.map((run) => (
                  <li key={run.id}>
                    <div>
                      <strong>{runTitle(state, run)}</strong> {run.outputs.map((o) => o.name).join(", ")}
                      <div className="em-summary">{run.summary}</div>
                    </div>
                    <button type="button" className="link-button" disabled={state.running} onClick={() => void embed.remove(run.id)}>
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
        <footer className="fj-foot">
          <span className="cc-note">
            Not yet compared with FlowJo's own maps; the same settings and seed give the same result every time.
          </span>
        </footer>
      </div>
    </div>
  );
}
