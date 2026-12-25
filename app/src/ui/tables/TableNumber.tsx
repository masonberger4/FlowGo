import type { MathRequest } from "../../state/math";
import { limitSign, shareText } from "../../state/offScale";
import type { PreviewRow } from "../../state/tables";
import { MathNumber } from "../math/MathNumber";

/** One cell of a preview, with what it rests on when many of its cells are off the instrument's scale. */
export function TableNumber({ row, at, request }: { row: PreviewRow; at: number; request: MathRequest | null }) {
  const mark = row.marks?.find((one) => one.cell === at);
  if (mark === undefined) return <MathNumber request={request}>{row.cells[at]}</MathNumber>;
  const share = shareText(mark);
  return (
    <span className="tables-marked" title={mark.why}>
      {share !== "" && <span className="tables-off-scale">{share}</span>}
      <MathNumber request={request}>
        {limitSign(mark.limit)}
        {row.cells[at]}
      </MathNumber>
    </span>
  );
}
