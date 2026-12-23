// Only DOM construction and presentation. The guest chooses all data, ordering,
// pagination, selection and chart buckets.
const element = id => document.getElementById(id);
const bars = Array.from({length: 32}, () => element("chart").appendChild(document.createElement("div")));
const rows = Array.from({length: 7}, (_, i) => {
  const button = document.createElement("button");
  button.className = "line";
  button.id = "row" + i;
  button.hidden = true;
  for (let j = 0; j < 5; j++) button.append(document.createElement("span"));
  element("rows").append(button);
  return button;
});

export const display = {
  playback(busy, playing) {
    element("replay").disabled = busy;
    element("pause").disabled = !playing;
    element("stop").disabled = !busy;
  },
  services(names) {
    const select = element("service");
    const active = select.value;
    const values = names ? names.split("\n") : [];
    select.replaceChildren(new Option("All services", ""), ...values.map(s => new Option(s, s)));
    if (values.includes(active)) select.value = active;
  },
  bar(i, ms, maximum, failed) {
    const bar = bars[i];
    bar.style.height = (maximum ? 100 * ms / maximum : 0) + "%";
    bar.classList.toggle("error", failed);
    bar.title = ms + " ms";
  },
  row(i, time, service, path, status, ms, selected) {
    const button = rows[i];
    button.hidden = !status;
    button.setAttribute("aria-pressed", String(selected));
    button.classList.toggle("error", status >= 400);
    [time, service, path, status, ms + " ms"].forEach((value, j) => {
      button.children[j].textContent = value;
    });
  }
};

export const controls = [
  ...["service", "outcome", "sort"].map(key => [key, "change"]),
  ...["replay", "pause", "stop", "prev", "next", ...rows.map(r => r.id)].map(key => [key, "click"])
];
export const elements = Object.fromEntries([
  ...controls.map(([key]) => key), "filename", "state", "count", "errors", "p50", "p95", "max",
  "from", "to", "pages", "route", "origin", "response", "elapsed", "timestamp", "trace-id"
].map(key => [key, element(key)]));

export function enable(inspect) {
  const file = element("file");
  for (const [key] of controls) elements[key].disabled = false;
  display.playback(false, false);
  let selection = 0;
  file.disabled = false;
  file.onchange = async () => {
    const [source] = file.files;
    if (!source) return;
    const current = ++selection;
    file.value = "";
    if (source.size > 256 * 1024) {
      elements.state.textContent = "File exceeds 256 KiB";
      return;
    }
    try {
      const text = await source.text();
      if (current !== selection) return;
      inspect(text);
      elements.filename.textContent = source.name;
    } catch (e) {
      if (current === selection) elements.state.textContent = e.message;
    }
  };
  elements.replay.onclick = () => {
    ++selection;
    // Block duplicate clicks before the guest receives the queued event.
    display.playback(true, false);
  };
  document.body.dataset.ready = "true";
}
