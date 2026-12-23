import { initialize } from "./app/index.js";
import { createBrowserHost } from "./app/host.js";
import { display, controls, elements, enable } from "./display.js";

const host = createBrowserHost({
  elements, requests: { trace: new URL("./sample.tsv", import.meta.url) },
  timers: true, log: message => console.info(message)
});
function failure(error) {
  if (error.name !== "AbortError") {
    elements.state.textContent = error.message;
    console.error(error);
  }
}
try {
  const app = await initialize({ ...host.imports, "relay:viewer/display@0.1.0": display });
  window.addEventListener("pagehide", event => { if (!event.persisted) app._util.stop(); });
  for (const [key, event] of controls) app.watch(key, event).catch(failure);
  await app.start();
  enable(app.inspect);
} catch (e) {
  host.stop();
  failure(e);
}
