import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { currentHost } from "./host";
import { FlowJoStore, installFlowJo } from "./state/flowjo";
import { installStore, Store } from "./state/store";
import { App } from "./ui/App";
import "./styles/tokens.css";
import "./styles/app.css";
import "./styles/assistant.css";
import "./styles/flowjo.css";
import "./styles/cells.css";
import "./styles/derived.css";

const store = new Store(currentHost());
installStore(store);
installFlowJo(new FlowJoStore(store));
void store.boot();

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root element.");
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
