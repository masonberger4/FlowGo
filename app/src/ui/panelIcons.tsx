// Icons of the gating tree and statistics panels, drawn for FlowGo on the
// same 16 by 16 grid and stroke weight as `icons.tsx`.

import type { ReactNode } from "react";
import type { PopulationKind } from "../engine/types";

function Icon({ children, size = 16 }: { children: ReactNode; size?: number }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

/** Points right; the stylesheet turns it down when a line is open. */
export const TwistIcon = () => (
  <Icon size={12}>
    <path d="m6 3.5 4.5 4.5L6 12.5" />
  </Icon>
);

export const EyeIcon = () => (
  <Icon>
    <path d="M1.5 8S4 3.5 8 3.5 14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8Z" />
    <circle cx="8" cy="8" r="1.75" />
  </Icon>
);

export const PencilIcon = () => (
  <Icon>
    <path d="m10.5 2.5 3 3L6 13l-3.5.5L3 10l7.5-7.5Z" />
    <path d="m9 4 3 3" />
  </Icon>
);

export const TrashIcon = () => (
  <Icon>
    <path d="M2.5 4.5h11" />
    <path d="M6 4.5v-2h4v2" />
    <path d="m4 4.5.6 8.2a1 1 0 0 0 1 .8h4.8a1 1 0 0 0 1-.8l.6-8.2" />
  </Icon>
);

export const CopyIcon = () => (
  <Icon>
    <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
    <path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" />
  </Icon>
);

export const SpreadIcon = () => (
  <Icon>
    <path d="M2.5 8h7" />
    <path d="m7 5 3 3-3 3" />
    <path d="M13.5 3v10" />
  </Icon>
);

/** All of a sample's events: the top of every gating tree. */
export const AllEventsGlyph = () => (
  <Icon>
    <circle cx="8" cy="8" r="5.5" />
    <circle cx="6.2" cy="7" r="0.6" fill="currentColor" stroke="none" />
    <circle cx="9.4" cy="6.2" r="0.6" fill="currentColor" stroke="none" />
    <circle cx="8.4" cy="9.6" r="0.6" fill="currentColor" stroke="none" />
    <circle cx="10.4" cy="8.8" r="0.6" fill="currentColor" stroke="none" />
    <circle cx="6" cy="9.8" r="0.6" fill="currentColor" stroke="none" />
  </Icon>
);

/** The shape a population is cut out with. */
export function KindGlyph({ kind }: { kind: PopulationKind }) {
  switch (kind) {
    case "polygon":
      return (
        <Icon>
          <path d="M3 6 8.5 2.5 13.5 7 11 13.5 4.5 12Z" />
        </Icon>
      );
    case "rectangle":
      return (
        <Icon>
          <rect x="2.5" y="4" width="11" height="8" rx="0.5" />
        </Icon>
      );
    case "ellipse":
      return (
        <Icon>
          <ellipse cx="8" cy="8" rx="6" ry="4" transform="rotate(-24 8 8)" />
        </Icon>
      );
    case "range":
      return (
        <Icon>
          <path d="M3 4v8" />
          <path d="M13 4v8" />
          <path d="M3 8h10" />
        </Icon>
      );
    case "not":
      return (
        <Icon>
          <circle cx="8" cy="8" r="5.5" />
          <path d="m4.2 11.8 7.6-7.6" />
        </Icon>
      );
    case "and":
      return (
        <Icon>
          <circle cx="6" cy="8" r="4" />
          <circle cx="10" cy="8" r="4" />
          <path d="M8 5.2v5.6" />
        </Icon>
      );
    case "or":
      return (
        <Icon>
          <circle cx="6" cy="8" r="4" />
          <circle cx="10" cy="8" r="4" />
        </Icon>
      );
  }
}

/** Two bead sets: small beads and large beads. */
export const PlexIcon = () => (
  <svg className="icon" width={16} height={16} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
    <circle cx="3.5" cy="4" r="1.5" />
    <circle cx="3.5" cy="9" r="1.5" />
    <circle cx="10.5" cy="5" r="2.6" />
    <circle cx="10.5" cy="11.5" r="2.6" />
  </svg>
);

/** A plate: a grid of wells. */
export const PlateIcon = () => (
  <svg className="icon" width={16} height={16} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <circle cx="5" cy="6" r="1" fill="currentColor" stroke="none" />
    <circle cx="8" cy="6" r="1" />
    <circle cx="11" cy="6" r="1" fill="currentColor" stroke="none" />
    <circle cx="5" cy="10" r="1" />
    <circle cx="8" cy="10" r="1" fill="currentColor" stroke="none" />
    <circle cx="11" cy="10" r="1" />
  </svg>
);

/** A table with a heading row. */
export const TableIcon = () => (
  <svg className="icon" width={16} height={16} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <path d="M1.5 6.2h13M1.5 9.8h13M6 6.2v7.3" />
  </svg>
);
