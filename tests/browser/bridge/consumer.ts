import { initialize } from "bridge-app";
import { createBrowserHost } from "bridge-app/host.js";

const host = createBrowserHost({
  elements: { start: document.createElement("button") },
  requests: { ok: "/chunks" },
  timers: true,
  log: text => console.log(text)
});
const instance = await initialize(host.imports);
const label: string = await instance.listen();
instance._util.stop();
// @ts-expect-error the selected world also requires elements, requests and a logger
initialize(createBrowserHost({timers: true}).imports);
