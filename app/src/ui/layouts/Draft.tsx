import { useEffect, useRef, useState } from "react";

/**
 * A field that is stored when the person leaves it or presses Enter, not on every key, so one edit is one
 * step of undo. Escape puts the stored value back.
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
