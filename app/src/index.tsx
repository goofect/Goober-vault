import { render } from "solid-js/web";
import { App } from "./App";
import { installKeys } from "./commands";
import { host } from "./host";
import { handleVaultEvent, reopenLastFolder } from "./state/vault";
import "./styles/index.css";

installKeys();
render(() => <App />, document.getElementById("root")!);

// Close the startup timer after the first frame is actually painted.
requestAnimationFrame(() =>
  requestAnimationFrame(() => {
    void host.uiReady();
    void host.subscribe(handleVaultEvent)
      .then(() => reopenLastFolder())
      .catch((error) => console.error("Could not subscribe to vault events:", error));
  }),
);
