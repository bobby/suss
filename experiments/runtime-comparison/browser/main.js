import { display, controls, elements, enable } from "./display.js";
Object.assign(window, { relayPlayback: display.playback, relayBar: display.bar, relayRow: display.row, relayServices: display.services });
await import("./bundle.js");
for (const [key, event] of controls) {
  elements[key].addEventListener(event, () => window.relayControl(key));
}
await window.relayStart();
enable(window.relayInspect);
