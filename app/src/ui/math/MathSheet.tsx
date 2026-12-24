import { useEffect, useRef } from "react";
import "../../styles/math.css";
import { errorMessage } from "../../engine/types";
import { mathStore, mathText, type MathReply, useMathState } from "../../state/math";
import { useStore } from "../../state/store";
import { CloseIcon, WarningIcon } from "../icons";
import { useEscape } from "../keys";
import { CopyIcon } from "../panelIcons";

/** The window that shows the math behind a number, over whatever screen the number is on. */
export function MathSheet() {
  const store = useStore();
  const math = mathStore(store);
  const { pages } = useMathState(math);
  const page = pages[pages.length - 1];
  const open = page !== undefined;
  const close = useRef<HTMLButtonElement>(null);
  useEscape(open, math.close);

  // The keys go to the window while it is open, and then back to the number.
  useEffect(() => {
    if (!open) return;
    const before = document.activeElement;
    close.current?.focus();
    return () => {
      if (before instanceof HTMLElement) before.focus();
    };
  }, [open]);

  if (page === undefined) return null;
  const reply = page.math;

  const copy = (shown: MathReply) => {
    navigator.clipboard.writeText(mathText(shown)).then(
      () => store.toast("info", "Copied the math."),
      (error: unknown) => store.toast("error", `The math could not be copied. ${errorMessage(error)}`),
    );
  };

  return (
    <div
      className="fj-veil math-veil"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) math.close();
      }}
    >
      <div className="fj-sheet math-sheet" role="dialog" aria-modal="true" aria-label="The math">
        <header className="fj-head math-head">
          <div className="fj-title">
            <span className="fj-kicker">The math</span>
            <h2>{reply?.title ?? (page.failure === null ? "Working it out…" : "No math to show")}</h2>
            {reply !== null && <span className="math-place">{reply.place}</span>}
          </div>
          <div className="fj-space" />
          {pages.length > 1 && (
            <button type="button" className="button" onClick={math.back}>
              Back
            </button>
          )}
          <button
            type="button"
            className="icon-button"
            title="Copy the math"
            aria-label="Copy the math"
            disabled={reply === null}
            onClick={() => reply !== null && copy(reply)}
          >
            <CopyIcon />
          </button>
          <button ref={close} type="button" className="icon-button" aria-label="Close the math" title="Close (Esc)" onClick={math.close}>
            <CloseIcon />
          </button>
        </header>
        <div className="math-body" aria-busy={reply === null && page.failure === null}>
          {page.failure !== null && (
            <p className="inspector-note" role="alert">
              <WarningIcon />
              <span>{page.failure}</span>
            </p>
          )}
          {reply !== null && <Page math={reply} onOpen={math.follow} />}
        </div>
      </div>
    </div>
  );
}

function Page({ math, onOpen }: { math: MathReply; onOpen: (request: NonNullable<MathReply["inputs"][number]["open"]>) => void }) {
  return (
    <>
      <section>
        <h3>Formula</h3>
        <p className="math-formula">{math.formula}</p>
      </section>
      {math.inputs.length > 0 && (
        <section>
          <h3>What went in</h3>
          <dl className="math-inputs">
            {math.inputs.map((input, at) => (
              <div key={at}>
                <dt>{input.name}</dt>
                <dd>
                  {input.open === null ? (
                    (input.value ?? "empty")
                  ) : (
                    <button type="button" className="math-number" onClick={() => input.open !== null && onOpen(input.open)}>
                      {input.value ?? "empty"}
                    </button>
                  )}
                </dd>
              </div>
            ))}
          </dl>
        </section>
      )}
      {math.steps.length > 0 && (
        <section>
          <h3>Steps</h3>
          <ol className="math-steps">
            {math.steps.map((step, at) => (
              <li key={at}>
                {step.what !== "" && <span className="math-what">{step.what}</span>}
                <span className="math-line">
                  {step.math} <span className="math-equals">=</span> <strong>{step.result ?? "empty"}</strong>
                </span>
              </li>
            ))}
          </ol>
        </section>
      )}
      <section className="math-result">
        <h3>Result in full</h3>
        <p data-math="result">{math.result ?? "No value"}</p>
      </section>
      {math.notes.map((note) => (
        <p key={note} className="math-note">
          {note}
        </p>
      ))}
    </>
  );
}
