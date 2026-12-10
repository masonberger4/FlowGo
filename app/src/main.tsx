import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { currentHost } from "./host";
import { installStore, Store } from "./state/store";
import { App } from "./ui/App";
import "./styles/tokens.css";
import "./styles/app.css";

const store = new Store(currentHost());
installStore(store);
void store.boot();

const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root element.");
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
