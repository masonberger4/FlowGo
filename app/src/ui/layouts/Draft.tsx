import { useEffect, useRef, useState } from "react";

/**
 * A field that is stored when the person leaves it or presses Enter, not on every key, so one edit is one
 * step of undo. Escape puts the stored value back. With `lines` it holds text of several lines.
 */
export function Draft({
  value,
  onCommit,
  label,
  type = "text",
  className,
  min,
  max,
  step,
  placeholder,
  lines,
}: {
  value: string;
  onCommit: (value: string) => void;
  label: string;
  type?: "text" | "number" | "color";
  className?: string;
  min?: number;
  max?: number;
  step?: number;
  placeholder?: string;
  /** For text of several lines: a box this many lines high, where Enter starts a new line and Ctrl+Enter stores. */
  lines?: number;
}) {
  const [draft, setDraft] = useState(value);
  // What was last sent, so Enter and the blur after it store once.
  const sent = useRef(value);
  useEffect(() => {
    setDraft(value);
    sent.current = value;
  }, [value]);
  const commit = () => {
    if (draft === sent.current) return;
    sent.current = draft;
    onCommit(draft);
  };
  if (lines !== undefined) {
    return (
      <textarea
        className={className}
        aria-label={label}
        title={label}
        value={draft}
        rows={lines}
        placeholder={placeholder}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
            event.preventDefault();
            commit();
          } else if (event.key === "Escape") {
            setDraft(value);
          }
        }}
      />
    );
  }
  return (
    <input
      type={type}
      className={className}
      aria-label={label}
      title={label}
      value={draft}
      min={min}
      max={max}
      step={step}
      placeholder={placeholder}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          commit();
        } else if (event.key === "Escape") {
          setDraft(value);
        }
      }}
    />
  );
}
