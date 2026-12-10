import { useLayoutEffect, useRef, useState } from "react";
import { percent, type Series, shortDetector, type Spectra, tintColor } from "./series";

const HEIGHT = 250;
const MARGIN = { left: 44, right: 16, top: 14, bottom: 62 };
const GRID = [0, 0.25, 0.5, 0.75, 1];
/** The most lines a tooltip lists. */
const TOOLTIP_ROWS = 8;

function Swatch({ line }: { line: Series }) {
  return <span className={`comp-swatch ${line.kind}`} style={{ background: tintColor(line.tint) }} />;
}

/**
 * The signatures as lines over the detectors: one per stain, in its colour, and one in grey for each kind of
 * autofluorescence. Hovering a detector lists every line's value there; hovering a name in the legend brings
 * its line forward. The matrix table below it holds the same numbers.
 */
export function SpectrumChart({ spectra, title }: { spectra: Spectra; title: string }) {
  const frame = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(720);
  const [focus, setFocus] = useState<string | null>(null);
  const [hover, setHover] = useState<number | null>(null);

  useLayoutEffect(() => {
    const element = frame.current;
    if (element === null) return;
    const measure = () => setWidth(Math.max(320, element.clientWidth));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const { detectors, series } = spectra;
  const count = detectors.length;
  const plotWidth = width - MARGIN.left - MARGIN.right;
  const plotHeight = HEIGHT - MARGIN.top - MARGIN.bottom;
  const x = (at: number) => MARGIN.left + (count <= 1 ? plotWidth / 2 : (at * plotWidth) / (count - 1));
  const y = (value: number) => MARGIN.top + (1 - Math.min(1, Math.max(0, value))) * plotHeight;

  const paths = series.map((line) =>
    line.values.map((value, at) => `${at === 0 ? "M" : "L"}${x(at).toFixed(1)} ${y(value).toFixed(1)}`).join(""),
  );

  // Every detector gets a tick; a name is written on as many as there is room for.
  const every = Math.max(1, Math.ceil((count * 15) / Math.max(1, plotWidth)));
  const stains = series.filter((line) => line.kind === "stain").length;
  const glow = series.length - stains;

  const move = (event: React.PointerEvent<SVGSVGElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const px = event.clientX - box.left;
    if (count === 0 || px < MARGIN.left - 12 || px > width - MARGIN.right + 12) {
      setHover(null);
      return;
    }
    const at = count <= 1 ? 0 : Math.round(((px - MARGIN.left) / plotWidth) * (count - 1));
    setHover(Math.min(count - 1, Math.max(0, at)));
  };

  const listed =
    hover === null
      ? []
      : series
          .map((line) => ({ line, value: line.values[hover] ?? 0 }))
          .sort((a, b) => b.value - a.value)
          .slice(0, TOOLTIP_ROWS);
  const hidden = hover === null ? 0 : series.length - listed.length;
  const tipLeft = hover === null ? 0 : x(hover);
  const tipOnLeft = tipLeft > width * 0.6;

  return (
    <figure className="comp-chart">
      <figcaption>
        <h3>{title}</h3>
        <p>Each line is one signal's light in every detector, as a share of its brightest detector.</p>
      </figcaption>
      {series.length > 1 && (
        <ul className="comp-legend" aria-label="Signals">
          {series.map((line) => (
            <li key={line.key}>
              <button
                type="button"
                className={focus === line.key ? "comp-legend-item on" : "comp-legend-item"}
                onPointerEnter={() => setFocus(line.key)}
                onPointerLeave={() => setFocus(null)}
                onFocus={() => setFocus(line.key)}
                onBlur={() => setFocus(null)}
              >
                <Swatch line={line} />
                <span>{line.label}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="comp-chart-frame" ref={frame}>
        <svg
          width={width}
          height={HEIGHT}
          role="img"
          aria-label={`${title}: ${stains} ${stains === 1 ? "stain" : "stains"}${
            glow > 0 ? ` and ${glow} autofluorescence ${glow === 1 ? "line" : "lines"}` : ""
          } over ${count} detectors. The table below holds the values.`}
          onPointerMove={move}
          onPointerLeave={() => setHover(null)}
        >
          {GRID.map((value) => (
            <g key={value}>
              <line className="comp-grid" x1={MARGIN.left} x2={width - MARGIN.right} y1={y(value)} y2={y(value)} />
              <text className="comp-tick" x={MARGIN.left - 8} y={y(value)} textAnchor="end" dominantBaseline="middle">
                {value === 0 ? "0" : `${value * 100}%`}
              </text>
            </g>
          ))}
          {detectors.map((name, at) => (
            <g key={name}>
              <line className="comp-grid" x1={x(at)} x2={x(at)} y1={y(0)} y2={y(0) + 4} />
              {at % every === 0 && (
                <text
                  className={hover === at ? "comp-tick on" : "comp-tick"}
                  textAnchor="end"
                  transform={`translate(${x(at) + 3} ${y(0) + 10}) rotate(-55)`}
                >
                  {shortDetector(name)}
                </text>
              )}
            </g>
          ))}
          {hover !== null && (
            <line className="comp-crosshair" x1={x(hover)} x2={x(hover)} y1={MARGIN.top} y2={y(0)} />
          )}
          {series.map((line, at) => {
            const faded = focus !== null && focus !== line.key;
            return (
              <g key={line.key} className={faded ? "comp-line faded" : "comp-line"} data-kind={line.kind}>
                <path d={paths[at]} stroke={tintColor(line.tint)} />
                {line.peak !== null && line.values[line.peak] !== undefined && (
                  <circle cx={x(line.peak)} cy={y(line.values[line.peak] ?? 0)} r={4} fill={tintColor(line.tint)} />
                )}
              </g>
            );
          })}
          {hover !== null &&
            listed.map(({ line, value }) => (
              <circle
                key={line.key}
                className="comp-hover-dot"
                cx={x(hover)}
                cy={y(value)}
                r={3.5}
                fill={tintColor(line.tint)}
              />
            ))}
        </svg>
        {hover !== null && (
          <div
            className="comp-tip"
            role="status"
            style={tipOnLeft ? { right: width - tipLeft + 12 } : { left: tipLeft + 12 }}
          >
            <div className="comp-tip-head">{detectors[hover]}</div>
            {listed.map(({ line, value }) => (
              <div className="comp-tip-row" key={line.key}>
                <Swatch line={line} />
                <span className="clip">{line.label}</span>
                <span className="tabular">{percent(value)}%</span>
              </div>
            ))}
            {hidden > 0 && <div className="comp-tip-more">and {hidden} lower</div>}
          </div>
        )}
      </div>
    </figure>
  );
}
