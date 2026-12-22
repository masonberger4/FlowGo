// The list that opens from an axis title on the plot: what the axis can
// show, to pick from with a click. The 120 parameters of a spectral
// cytometer come in sections, some of them folded, with a box to type part
// of a name into that looks through all of them.

import { type KeyboardEvent, type ReactNode, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";

export interface AxisChoice<T> {
  value: T;
  /** The whole of its name, which is what is searched. */
  title: string;
  /** What the list shows for it, where that is not the title. */
  name?: string;
  /** Beside the name, in grey. */
  detail?: string;
}

export interface AxisSection<T> {
  title?: string;
  /** It starts closed, unless it holds what is chosen. */
  folded?: boolean;
  choices: readonly AxisChoice<T>[];
}

/** The choices whose title holds every word of `typed`, in any case. */
export function matching<T>(choices: readonly AxisChoice<T>[], typed: string): AxisChoice<T>[] {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...choices];
  return choices.filter((choice) => {
    const title = choice.title.toLowerCase();
    return words.every((word) => title.includes(word));
  });
}

export interface AxisPickerProps<T> {
  /** What is being picked, for screen readers: "X axis parameter". */
  label: string;
  sections: readonly AxisSection<T>[];
  chosen: T;
  /** With a box to type part of a name into. */
  searched?: boolean;
  /** What the empty box says. */
  hint?: string;
  onChoose: (value: T) => void;
  onClose: () => void;
  /** Under the list, such as the way to the axis's scale. */
  children?: ReactNode;
}

export function AxisPicker<T extends string | number>(props: AxisPickerProps<T>) {
  const { label, sections, chosen, searched = false, hint = "Find a parameter", onChoose, onClose, children } = props;
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const prefix = useId();
  const [typed, setTyped] = useState("");
  const searching = typed.trim() !== "";
  // The folded sections, by title, that are open.
  const [unfolded, setUnfolded] = useState<ReadonlySet<string>>(
    () =>
      new Set(
        sections
          .filter((section) => section.choices.some((choice) => choice.value === chosen))
          .map((section) => section.title ?? ""),
      ),
  );
  // What is on show. A search looks into the folded sections too.
  const shown = useMemo(
    () =>
      sections
        .map((section) => {
          const title = section.title ?? "";
          const folds = section.folded === true && !searching;
          const open = !folds || unfolded.has(title);
          return { title, folds, open, choices: open ? matching(section.choices, typed) : [] };
        })
        .filter((section) => section.folds || section.choices.length > 0),
    [sections, typed, searching, unfolded],
  );
  // What the arrow keys go through: the headings that fold, and the choices.
  const stops = useMemo(
    () =>
      shown.flatMap((section) => [
        ...(section.folds ? [{ key: `fold ${section.title}`, fold: section.title, value: null }] : []),
        ...section.choices.map((choice) => ({ key: `choice ${choice.value}`, fold: null, value: choice.value })),
      ]),
    [shown],
  );
  const [pointed, setActive] = useState<string | null>(`choice ${chosen}`);
  // Typing moves to the first match. It is worked out here and not set
  // afterwards, so that Enter right after the last letter finds it.
  const active = stops.some((stop) => stop.key === pointed) ? pointed : (stops[0]?.key ?? null);
  const at = stops.findIndex((stop) => stop.key === active);

  useLayoutEffect(() => {
    (searched ? root.current?.querySelector("input") : list.current)?.focus();
  }, [searched]);

  useLayoutEffect(() => {
    list.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, stops]);

  useEffect(() => {
    // A press on the axis title is the title's own business: it closes the list.
    const outside = (event: PointerEvent) => {
      const within = root.current?.parentElement;
      if (within && event.target instanceof Node && !within.contains(event.target)) onClose();
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [onClose]);

  /** The keys go back to the axis title when the list is done with. */
  const leave = () => root.current?.parentElement?.querySelector<HTMLElement>(":scope > button")?.focus();
  const pick = (value: T) => {
    leave();
    onChoose(value);
  };
  const fold = (title: string) => {
    const next = new Set(unfolded);
    if (!next.delete(title)) next.add(title);
    setUnfolded(next);
  };

  const key = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      leave();
      onClose();
      return;
    }
    // A button under the list has its own keys.
    if (event.target instanceof HTMLButtonElement) return;
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step !== 0 && stops.length > 0) {
      event.preventDefault();
      const next = at < 0 ? (step > 0 ? 0 : stops.length - 1) : Math.min(stops.length - 1, Math.max(0, at + step));
      setActive(stops[next]?.key ?? null);
    } else if (event.key === "Home" || event.key === "End") {
      if (event.target instanceof HTMLInputElement && typed !== "") return;
      event.preventDefault();
      setActive(stops[event.key === "Home" ? 0 : stops.length - 1]?.key ?? null);
    } else if (event.key === "Enter") {
      event.preventDefault();
      const stop = stops[at];
      if (stop === undefined) return;
      if (stop.fold !== null) fold(stop.fold);
      else if (stop.value !== null) pick(stop.value);
    }
  };

  const id = (stop: string) => prefix + stop.replace(/[^A-Za-z0-9_-]/g, "_");
  return (
    <div ref={root} className="axis-picker" onKeyDown={key}>
      {searched && (
        <input
          type="text"
          role="combobox"
          aria-label={`Find ${label}`}
          aria-expanded="true"
          aria-controls={`${prefix}list`}
          aria-activedescendant={active === null ? undefined : id(active)}
          placeholder={hint}
          autoComplete="off"
          spellCheck={false}
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
        />
      )}
      <div
        ref={list}
        id={`${prefix}list`}
        className="axis-list"
        role="listbox"
        aria-label={label}
        tabIndex={searched ? -1 : 0}
        aria-activedescendant={searched || active === null ? undefined : id(active)}
      >
        {shown.map((section) => (
          <div key={section.title} className="axis-section" role="group" aria-label={section.title || undefined}>
            {section.folds ? (
              <button
                type="button"
                id={id(`fold ${section.title}`)}
                className="axis-heading"
                tabIndex={-1}
                aria-expanded={section.open}
                data-active={active === `fold ${section.title}`}
                // The keys stay in the search box.
                onPointerDown={(event) => event.preventDefault()}
                onMouseDown={(event) => event.preventDefault()}
                onPointerMove={() => setActive(`fold ${section.title}`)}
                onClick={() => fold(section.title)}
              >
                <span>{section.title}</span>
                <span aria-hidden="true">{section.open ? "⌄" : "›"}</span>
              </button>
            ) : (
              section.title !== "" && <div className="axis-heading">{section.title}</div>
            )}
            {section.choices.map((choice) => {
              const stop = `choice ${choice.value}`;
              return (
                <div
                  key={choice.value}
                  id={id(stop)}
                  className="axis-choice"
                  role="option"
                  aria-selected={choice.value === chosen}
                  data-active={stop === active}
                  title={choice.title}
                  onPointerMove={() => setActive(stop)}
                  onClick={() => pick(choice.value)}
                >
                  <span className="clip">{choice.name ?? choice.title}</span>{" "}
                  {choice.detail !== undefined && <span className="axis-detail">{choice.detail}</span>}
                </div>
              );
            })}
          </div>
        ))}
        {stops.length === 0 && <div className="none">Nothing matches “{typed.trim()}”.</div>}
      </div>
      {children}
    </div>
  );
}
