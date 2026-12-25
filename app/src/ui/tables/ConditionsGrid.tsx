import { type CSSProperties, useLayoutEffect, useMemo, useRef, useState } from "react";
import { arrange, type Place } from "../../state/conditions";
import type { MathRequest } from "../../state/math";
import type { ColumnRecord, PreviewRow, TablePreview } from "../../state/tables";
import { MathNumber } from "../math/MathNumber";
import { TableNumber } from "./TableNumber";

/** The part of the width that the columns staying in view may take. */
const STUCK_SHARE = 0.5;

/**
 * A table by condition: each statistic's numbers under one heading. The
 * headings stay in view on the way down, and what the wells hold on the way
 * to the right, as far as that leaves room for the numbers.
 */
export function ConditionsGrid({
  preview,
  places,
  columns,
  mathOf,
}: {
  preview: TablePreview;
  places: readonly Place[];
  /** The table's columns, hidden ones included. */
  columns: readonly ColumnRecord[];
  mathOf: (row: PreviewRow, visible: number) => MathRequest | null;
}) {
  const { held, wells, blocks, withoutSd } = useMemo(() => arrange(preview, places, columns), [preview, places, columns]);
  const box = useRef<HTMLDivElement>(null);
  // How far from the left each column that stays in view stands.
  const [lefts, setLefts] = useState<readonly number[]>([]);
  useLayoutEffect(() => {
    const scroller = box.current;
    if (scroller === null) return;
    const measure = () => {
      const next: number[] = [];
      let left = 0;
      for (const cell of scroller.querySelectorAll<HTMLElement>("thead .tables-held")) {
        const width = cell.getBoundingClientRect().width;
        if (left + width > scroller.clientWidth * STUCK_SHARE) break;
        next.push(left);
        left += width;
      }
      setLefts((now) => (now.length === next.length && now.every((value, at) => value === next[at]) ? now : next));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(scroller);
    if (scroller.firstElementChild !== null) observer.observe(scroller.firstElementChild);
    return () => observer.disconnect();
  }, [preview]);
  const stuck = (order: number): { className: string; style?: CSSProperties } => {
    const left = lefts[order];
    return left === undefined ? { className: "tables-held" } : { className: "tables-held tables-stuck", style: { left } };
  };

  return (
    <>
      <div className="tables-grid" ref={box}>
        <table className="fj-table tables-conditions-grid" aria-label="Preview">
          <thead>
            <tr>
              {held.map((at, order) => (
                <th key={at} rowSpan={2} {...stuck(order)}>
                  {preview.headers[at]}
                </th>
              ))}
              {wells !== null && (
                <th rowSpan={2} className="tables-number" title="How many wells have a value">
                  Wells
                </th>
              )}
              {blocks.map((block) => (
                <th key={block.parts[0]?.at} colSpan={block.parts.length} scope="colgroup" className="tables-block tables-first" title={block.full}>
                  <span>{block.label}</span>
                </th>
              ))}
            </tr>
            <tr>
              {blocks.flatMap((block) =>
                block.parts.map(({ name, at }, order) => (
                  <th key={at} className={order === 0 ? "tables-number tables-first" : "tables-number"} title={`${block.full}: ${name}`}>
                    {name.replace(/ (to|from) control$/, "")}
                  </th>
                )),
              )}
            </tr>
          </thead>
          <tbody>
            {preview.rows.map((row, index) => (
              <tr key={index}>
                {held.map((at, order) => (
                  <td key={at} title={row.cells[at]} {...stuck(order)}>
                    {row.cells[at]}
                  </td>
                ))}
                {wells !== null && (
                  <td>
                    <MathNumber request={mathOf(row, wells)}>{row.cells[wells]}</MathNumber>
                  </td>
                )}
                {blocks.flatMap((block) =>
                  block.parts.map(({ at }, order) => (
                    <td key={at} className={order === 0 ? "tables-first" : undefined}>
                      <TableNumber row={row} at={at} request={mathOf(row, at)} />
                    </td>
                  )),
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {withoutSd > 0 && (
        <p className="derived-none">
          {withoutSd === blocks.length ? "No SD is shown" : "Some SDs are not shown"}: no condition has two wells with a value.
        </p>
      )}
    </>
  );
}
