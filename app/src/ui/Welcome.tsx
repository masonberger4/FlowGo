import holidayLogo from "../assets/holiday-logo.png";
import { useFlowJo } from "../state/flowjo";
import { useAppState, useStore } from "../state/store";
import { CloseIcon, Mark } from "./icons";
import { isHolidaySeason } from "./season";

function when(unixMs: number): string {
  return new Date(unixMs).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** What FlowGo shows before a workspace is open. */
export function Welcome() {
  const store = useStore();
  const flowjo = useFlowJo();
  const { info, fatal } = useAppState();
  const recent = info?.recent ?? [];

  return (
    <main className="welcome">
      <div className="welcome-card">
        {isHolidaySeason() ? (
          <img className="welcome-holiday" src={holidayLogo} width={160} height={160} alt="Flow Ho Ho" />
        ) : (
          <Mark size={56} />
        )}
        <h1>FlowGo</h1>
        <p className="welcome-line">
          A workspace holds your samples and everything you do with them. Every change is written to it as you make
          it, so there is nothing to save and nothing to lose.
        </p>
        {fatal !== null && <p className="welcome-error">{fatal}</p>}
        <div className="welcome-actions">
          <button type="button" className="button primary large" onClick={() => void store.newWorkspace()}>
            New workspace
          </button>
          <button type="button" className="button large" onClick={() => void store.openWorkspace()}>
            Open workspace
          </button>
        </div>
        <p className="welcome-flowjo">
          Coming from FlowJo?{" "}
          <button type="button" className="link" onClick={() => void flowjo.open()}>
            Open a FlowJo workspace
          </button>{" "}
          and keep its gates.
        </p>
        {recent.length > 0 && (
          <section className="recent" aria-label="Recent workspaces">
            <h2>Recent</h2>
            <ul>
              {recent.map((entry) => (
                <li key={entry.path} className={entry.exists ? "" : "gone"}>
                  <button
                    type="button"
                    className="recent-open"
                    disabled={!entry.exists}
                    onClick={() => void store.openWorkspace(entry.path)}
                  >
                    <span className="recent-name">{entry.name}</span>
                    <span className="recent-path">{entry.exists ? entry.path : `Not found: ${entry.path}`}</span>
                  </button>
                  <span className="recent-when">{when(entry.opened_unix_ms)}</span>
                  <button
                    type="button"
                    className="icon-button"
                    title="Take off this list"
                    aria-label={`Take ${entry.name} off this list`}
                    onClick={() => void store.forgetRecent(entry.path)}
                  >
                    <CloseIcon />
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </main>
  );
}
