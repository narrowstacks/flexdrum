// The settings of a key or dial. Stream Deck calls connectElgatoStreamDeckSocket when the page
// has loaded; the lists come from Flexdrum through the plugin.
const byId = (id) => document.getElementById(id);
const KINDS = {
  command: { label: "Command", list: "commands", about: "The key lights up while the command has a check mark, and dims while it does nothing." },
  slider: { label: "Slider", list: "sliders", about: "" },
  setup: { label: "Setup", list: "setups", about: "Applies the setup to the selected pictures." },
  scan: { label: "Start", list: "commands", only: ["Scan", "Preview", "PreviewAndScan"], first: "Scan", about: "The key shows how far the scan is. A press during a scan does nothing." },
};
const NOTES = {
  off: "Open Flexdrum on this computer to see the list.",
  "other-version": "This Flexdrum and this plugin have different versions. Update both.",
};

globalThis.connectElgatoStreamDeckSocket = (port, uuid, event, _info, actionInfo) => {
  const { action, context, payload } = JSON.parse(actionInfo);
  const kind = KINDS[action.split(".").pop()];
  const dial = payload.controller === "Encoder";
  let settings = payload.settings ?? {};
  const socket = new WebSocket(`ws://127.0.0.1:${port}`);
  const send = (message) => socket.send(JSON.stringify({ context: uuid, action, ...message }));

  byId("label-id").textContent = kind.label;
  byId("about").textContent = kind === KINDS.slider
    ? dial
      ? "Turn to move the slider. Press to reset it. Turns without a pause are one undo step."
      : "Hold the key to go on. Presses without a pause are one undo step."
    : kind.about;
  byId("row-way").hidden = kind !== KINDS.slider || dial;

  const show = () => {
    byId("way").value = settings.way ?? "up";
    byId("steps").value = String(settings.steps ?? 1);
    byId("row-steps").hidden = kind !== KINDS.slider || settings.way === "reset";
  };

  const fill = ({ link, catalog }) => {
    byId("note").hidden = link === "on";
    byId("note").textContent = NOTES[link] ?? "";
    const select = byId("id");
    const all = catalog?.[kind.list] ?? [];
    const items = kind.only ? all.filter((i) => kind.only.includes(i.id)) : all;
    const chosen = settings.id ?? kind.first;
    select.replaceChildren();
    if (!chosen) select.add(new Option("Choose...", ""));
    // The choice stays in the list while Flexdrum is closed or no longer has it.
    else if (!items.some((i) => i.id === chosen)) select.add(new Option(settings.name ?? chosen, chosen));
    const groups = new Map();
    for (const { id, name, group } of items) {
      if (!groups.has(group)) {
        const box = group ? Object.assign(document.createElement("optgroup"), { label: group }) : select;
        if (group) select.append(box);
        groups.set(group, box);
      }
      groups.get(group).append(new Option(name, id));
    }
    select.value = chosen ?? "";
  };

  const save = (change) => {
    settings = { ...settings, ...change };
    send({ event: "setSettings", payload: settings });
    show();
  };
  byId("id").addEventListener("change", ({ target }) => {
    if (target.value) save({ id: target.value, name: target.selectedOptions[0].text });
  });
  byId("way").addEventListener("change", ({ target }) => save({ way: target.value }));
  byId("steps").addEventListener("change", ({ target }) => save({ steps: Number(target.value) }));

  socket.addEventListener("open", () => {
    socket.send(JSON.stringify({ event, uuid }));
    send({ event: "sendToPlugin", payload: { ask: "catalog" } });
  });
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.event === "sendToPropertyInspector") fill(message.payload);
    if (message.event === "didReceiveSettings" && message.context === context) {
      settings = message.payload.settings;
      show();
    }
  });
  fill({ link: "on", catalog: null });
  show();
};
