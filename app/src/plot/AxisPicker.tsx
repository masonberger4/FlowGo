// The list that opens from an axis title on the plot: what the axis can
// show, to pick from with a click. A long list, such as the 120 parameters
// of a spectral cytometer, has a box to type part of a name into.

import { type KeyboardEvent, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

export interface AxisChoice<T> {
  value: T;
  title: string;
}

/** A list is searched from this many choices on. */
const SEARCHED_FROM = 9;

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
  choices: readonly AxisChoice<T>[];
  chosen: T;
  onChoose: (value: T) => void;
  onClose: () => void;
}

export function AxisPicker<T extends string | number>({ label, choices, chosen, onChoose, onClose }: AxisPickerProps<T>) {
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const [typed, setTyped] = useState("");
  const found = useMemo(() => matching(choices, typed), [choices, typed]);
  // The choice the arrow keys are on.
  const [active, setActive] = useState<T | null>(chosen);
  const at = found.findIndex((choice) => choice.value === active);
  const searched = choices.length >= SEARCHED_FROM;

  // Typing moves to the first match.
  useEffect(() => {
    setActive((current) => (found.some((choice) => choice.value === current) ? current : (found[0]?.value ?? null)));
  }, [found]);

  useLayoutEffect(() => {
    root.current?.querySelector<HTMLElement>(searched ? "input" : "ul")?.focus();
  }, [searched]);

  useLayoutEffect(() => {
    list.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, found]);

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

  const key = (event: KeyboardEvent) => {
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step !== 0 && found.length > 0) {
      event.preventDefault();
      const next = at < 0 ? (step > 0 ? 0 : found.length - 1) : Math.min(found.length - 1, Math.max(0, at + step));
      setActive(found[next]?.value ?? null);
    } else if (event.key === "Home" || event.key === "End") {
      if (event.target instanceof HTMLInputElement && typed !== "") return;
      event.preventDefault();
      setActive(found[event.key === "Home" ? 0 : found.length - 1]?.value ?? null);
    } else if (event.key === "Enter") {
      event.preventDefault();
      const choice = found[at];
      if (choice !== undefined) pick(choice.value);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      leave();
      onClose();
    }
  };

  const id = (value: T) => `axis-choice-${String(value).replace(/[^A-Za-z0-9_-]/g, "_")}`;
  return (
    <div ref={root} className="axis-picker" onKeyDown={key}>
      {searched && (
        <input
          type="text"
          role="combobox"
          aria-label={`Find ${label}`}
          aria-expanded="true"
          aria-controls="axis-choices"
          aria-activedescendant={active === null ? undefined : id(active)}
          placeholder="Find a parameter"
          autoComplete="off"
          spellCheck={false}
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
        />
      )}
      <ul
        ref={list}
        id="axis-choices"
        role="listbox"
        aria-label={label}
        tabIndex={searched ? -1 : 0}
        aria-activedescendant={searched || active === null ? undefined : id(active)}
      >
        {found.map((choice) => (
          <li
            key={choice.value}
            id={id(choice.value)}
            role="option"
            aria-selected={choice.value === chosen}
            data-active={choice.value === active}
            className="clip"
            title={choice.title}
            onPointerMove={() => setActive(choice.value)}
            onClick={() => pick(choice.value)}
          >
            {choice.title}
          </li>
        ))}
        {found.length === 0 && <li className="none">Nothing matches “{typed.trim()}”.</li>}
      </ul>
    </div>
  );
}
