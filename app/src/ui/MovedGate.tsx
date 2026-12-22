import { useState } from "react";
import { groupStore, useGroupState } from "../state/groups";
import { useAppState, useStore } from "../state/store";
import { type ApplyTarget, applyTargets, formatCount } from "./gateTree";
import { ChevronIcon, CloseIcon } from "./icons";
import { PopupMenu } from "./PopupMenu";

/**
 * After a gate was moved on one sample: a line that says so, and buttons to
 * apply the gates of that sample to its plate or to other samples. Null when
 * there is nothing to offer, as in a synchronized group, whose gates have
 * already moved together.
 */
export function useMovedGate(): { name: string; targets: ApplyTarget[]; first: ApplyTarget } | null {
  const { moved, focus, samples, selected } = useAppState();
  const { groups } = useGroupState(groupStore(useStore()));
  if (moved === null || moved.sample !== focus) return null;
  if (groups.some((group) => group.synchronized && group.members.includes(moved.sample))) return null;
  const targets = applyTargets(samples, selected, focus);
  const first = targets.find((target) => target.key === "plate") ?? targets[0];
  return first === undefined ? null : { name: moved.name, targets, first };
}

export function MovedGate({ name, targets, first }: { name: string; targets: ApplyTarget[]; first: ApplyTarget }) {
  const store = useStore();
  const { samples, focus, busy } = useAppState();
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const sample = samples.find((row) => row.id === focus);
  // Every other sample is the plate, when all of them are on it.
  const plate = first.key === "plate" || (sample?.plate != null && samples.every((row) => row.plate === sample.plate));
  const apply = (target: ApplyTarget) =>
    void (target.key === "all" ? store.copyGates() : store.copyGatesTo(target.ids));
  return (
    <div className="moved-gate" role="status">
      <span className="clip">
        <b>{name}</b> changed on {sample?.well ?? sample?.name ?? "this sample"} only.
      </span>
      <button
        type="button"
        className="button primary"
        disabled={busy !== null}
        title={`Copies every gate and scale of this sample to ${formatCount(first.ids.length)} other ${first.ids.length === 1 ? "sample" : "samples"}, in place of theirs. Undo takes it back.`}
        onClick={() => apply(first)}
      >
        {plate ? "Apply to plate" : "Apply to all"}
      </button>
      {targets.length > 1 && (
        <button
          type="button"
          className="button"
          aria-haspopup="menu"
          aria-expanded={menu !== null}
          disabled={busy !== null}
          onClick={(event) => {
            const box = event.currentTarget.getBoundingClientRect();
            setMenu({ x: box.left, y: box.top });
          }}
        >
          Apply to…
          <ChevronIcon />
        </button>
      )}
      <button
        type="button"
        className="icon-button"
        title="Keep the change on this sample"
        aria-label="Keep the change on this sample"
        onClick={() => store.dismissMoved()}
      >
        <CloseIcon />
      </button>
      {menu !== null && (
        <PopupMenu
          x={menu.x}
          y={menu.y}
          label="Apply to"
          items={targets.map((target) => ({
            label: target.label,
            hint: formatCount(target.ids.length),
            run: () => apply(target),
          }))}
          onClose={() => setMenu(null)}
        />
      )}
    </div>
  );
}
