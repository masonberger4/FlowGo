// The gate tools' icons, drawn for FlowGo on a 16 by 16 grid.

import type { ReactNode } from "react";
import type { Tool } from "./PlotSurface";

function Icon({ children }: { children: ReactNode }) {
  return (
    <svg
      width="16"
      height="16"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinejoin="round"
      strokeLinecap="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

const DRAWINGS: Record<Tool, ReactNode> = {
  select: <path d="M4 2.5v10l2.7-2.4 1.8 3.6 1.6-.8-1.8-3.5 3.5-.3z" />,
  polygon: (
    <>
      <path d="M3 6.2 8.4 2.5l4.6 3.2-1.6 6.8H4.6z" />
      <circle cx="3" cy="6.2" r="1.1" fill="currentColor" stroke="none" />
      <circle cx="13" cy="5.7" r="1.1" fill="currentColor" stroke="none" />
    </>
  ),
  rectangle: <rect x="2.5" y="4" width="11" height="8" rx="0.8" />,
  ellipse: <ellipse cx="8" cy="8" rx="5.6" ry="3.6" transform="rotate(-24 8 8)" />,
  quadrant: (
    <>
      <path d="M6.5 2v12M2 9.5h12" />
      <circle cx="6.5" cy="9.5" r="1.3" fill="currentColor" stroke="none" />
    </>
  ),
  bisector: (
    <>
      <path d="M8 2v12M2.6 8h3.2M10.2 8h3.2M4 6.6 2.6 8 4 9.4M12 6.6 13.4 8 12 9.4" />
    </>
  ),
  range: <path d="M3 3.5v9M13 3.5v9M3 8h10" />,
  auto: (
    <>
      <ellipse cx="7" cy="9" rx="4.6" ry="3.4" strokeDasharray="2 1.6" />
      <path d="M12.2 1.6v3.6M10.4 3.4H14" />
      <circle cx="7" cy="9" r="1.1" fill="currentColor" stroke="none" />
    </>
  ),
};

export function ToolIcon({ tool }: { tool: Tool }) {
  return <Icon>{DRAWINGS[tool]}</Icon>;
}
