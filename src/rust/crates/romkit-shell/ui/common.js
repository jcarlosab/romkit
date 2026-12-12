"use strict";
// IPC con Rust (romkit-shell) y diálogos comunes.
const $ = (id) => document.getElementById(id);
const pending = new Map();
let nextRequest = 1;
const eventHandlers = new Map();
window.reply = (id, value) => { const done = pending.get(id); pending.delete(id); if (done) done(value); };
window.onEvent = (name, value) => { const handler = eventHandlers.get(name); if (handler) handler(value); };
// `listen` registra el manejador de un evento; `window.onEvent` (que llama Rust) lo despacha.
function listen(name, handler) { eventHandlers.set(name, handler); }
function call(cmd, args = {}) {
  return new Promise((resolve) => {
    const id = nextRequest++;
    pending.set(id, resolve);
    window.ipc.postMessage(JSON.stringify({ id, cmd, ...args }));
  });
}
function closeWindow() { window.ipc.postMessage(JSON.stringify({ id: 0, cmd: "__close" })); }
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === "class") node.className = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (value !== undefined && value !== null && value !== false) node.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat()) if (child !== null && child !== undefined) node.append(child);
  return node;
}
// Diálogo modal: devuelve la etiqueta del botón pulsado (o null con Escape).
function ask(title, message, buttons) {
  return new Promise((resolve) => {
    const finish = (value) => { backdrop.remove(); resolve(value); };
    const row = el("div", { class: "buttons" }, buttons.map((b, i) =>
      el("button", { class: i === 0 ? "primary" : "", onclick: () => finish(b) }, b)));
    const backdrop = el("div", { class: "dialog-backdrop", role: "dialog", "aria-modal": "true" },
      el("div", { class: "dialog", style: "width: 440px" }, el("h2", {}, title), el("div", {}, message), row));
    backdrop.addEventListener("keydown", (e) => { if (e.key === "Escape") finish(null); });
    document.body.append(backdrop);
    row.querySelector("button").focus();
  });
}
document.addEventListener("contextmenu", (e) => { if (!e.target.closest("input, textarea")) e.preventDefault(); });
