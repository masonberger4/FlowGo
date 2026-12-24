import type { ReactNode } from "react";
import "../../styles/math.css";
import { type MathRequest, mathStore } from "../../state/math";
import { useStore } from "../../state/store";

/**
 * A derived number that opens to its math when it is clicked. Put it around
 * the number wherever one is shown. Without a request it is plain text.
 */
export function MathNumber({ request, children }: { request: MathRequest | null; children: ReactNode }) {
  const store = useStore();
  if (request === null) return <>{children}</>;
  return (
    <button type="button" className="math-number" aria-haspopup="dialog" onClick={() => mathStore(store).show(request)}>
      {children}
    </button>
  );
}
