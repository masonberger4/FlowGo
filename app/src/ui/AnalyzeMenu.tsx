import { useEffect } from "react";
import { compStore, useCompState } from "../state/comp";
import { heatmapStore, useHeatmapState } from "../state/heatmap";
import { layoutStore } from "../state/layouts";
import { legendplexStore, useLegendplexState } from "../state/legendplex";
import { qfacsStore, useQfacsState } from "../state/qfacs";
import { useAppState, useStore } from "../state/store";
import { tablesStore } from "../state/tables";
import { MatrixIcon } from "./comp/icons";
import { Menu, type MenuItem } from "./Menu";
import { PlateIcon, PlexIcon, TableIcon } from "./panelIcons";
import { BeadsIcon } from "./qfacs/charts";
import "../styles/comp.css";
import "../styles/heatmap.css";
import "../styles/legendplex.css";
import "../styles/qfacs.css";

/** The top bar's way into the analysis screens. It carries the name of the one that is open. */
export function AnalyzeMenu() {
  const store = useStore();
  const { workspace, busy, selected } = useAppState();
  const comp = compStore(store);
  const qfacs = qfacsStore(store);
  const legendplex = legendplexStore(store);
  const heat = heatmapStore(store);
  const compOpen = useCompState(comp).open;
  const qfacsOpen = useQfacsState(qfacs).open;
  const legendplexOpen = useLegendplexState(legendplex).open;
  const heatOpen = useHeatmapState(heat).open;

  // Another workspace has other samples, plates and setups: the screens start over.
  useEffect(() => {
    comp.reset();
    qfacs.reset();
    legendplex.reset();
    heat.reset();
  }, [comp, qfacs, legendplex, heat, workspace.path]);

  if (!workspace.open) return null;

  /** One screen at a time. */
  const only = (screen: { show: () => void }) => () => {
    for (const other of [comp, qfacs, legendplex, heat, layoutStore(store)]) {
      if (other !== screen) other.hide();
    }
    screen.show();
  };

  const items: MenuItem[] = [
    {
      label: "Compensation",
      icon: <MatrixIcon />,
      on: compOpen,
      title:
        selected.size >= 2
          ? "Build a compensation or unmixing matrix, starting with the selected samples as controls"
          : "Build a compensation or unmixing matrix from control samples",
      run: only(comp),
    },
    {
      label: "qFACS",
      icon: <BeadsIcon />,
      on: qfacsOpen,
      title: "Antigens per cell from Quantibrite PE beads",
      run: only(qfacs),
    },
    {
      label: "LEGENDplex",
      icon: <PlexIcon />,
      on: legendplexOpen,
      title: "Analyte concentrations from a LEGENDplex bead assay",
      run: only(legendplex),
    },
    {
      label: "Heat map",
      icon: <PlateIcon />,
      on: heatOpen,
      title: "Color each well of a plate by a statistic",
      run: only(heat),
    },
    {
      label: "Tables…",
      icon: <TableIcon />,
      title: "Statistics of many samples in one table",
      disabled: busy !== null,
      run: () => tablesStore(store).show(),
    },
  ];
  const open = items.find((item) => item.on);
  return <Menu label={open === undefined ? "Analyze" : `Analyze: ${open.label}`} on={open !== undefined} align="right" items={items} />;
}
