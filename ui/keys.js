"use strict";
// The menu "Set up the keyboard": the keyboard as a picture, with each console's buttons on its keys.
// app/src/keyboard.rs knows the keys and the colours.
let keyed = null;
const keysOpen = () => !!keyed;
const KEY_WIDTHS = { Backspace: 2, Tab: 1.5, Enter: 1.5, CapsLock: 1.75, ShiftLeft: 1.25, ShiftRight: 1.75, ControlLeft: 1.25, SuperLeft: 1.25, AltLeft: 1.25, Space: 6.25 };
const KEY_NAMES = { Escape: "Esc", Tab: "Tab", CapsLock: "Caps", ShiftLeft: "Shift", ShiftRight: "Shift", ControlLeft: "Ctrl", ControlRight: "Ctrl", SuperLeft: "Win", AltLeft: "Alt", AltRight: "AltGr",
  IntlBackslash: "<", Space: "Space", Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]", Backslash: "\\", Semicolon: ";", Quote: "'", Comma: ",", Period: ".", Slash: "/", Backspace: "Back", Enter: "Enter",
  Delete: "Del", Home: "Home", PageUp: "PgUp", PageDown: "PgDn", ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", "": "Fn" };
const keyName = code => KEY_NAMES[code] ?? code.replace(/^(Key|Digit)/, "");
// PlayStation's signs are drawn: no font here has them.
const SIGNS = { Cross: "M5 5L19 19M19 5L5 19", Circle: "M12 4a8 8 0 1 0 .01 0z", Square: "M5 5h14v14H5z", Triangle: "M12 4L21 19H3z" };
function sign(label, color) {
  const i = el("img", "sign");
  i.alt = "";
  i.src = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24"><path d="${SIGNS[label]}" fill="none" stroke="${color}" stroke-width="3" stroke-linejoin="round" stroke-linecap="round"/></svg>`)}`;
  return i;
}
// What fits on a key.
function shortLabel(c) {
  const way = { u: "↑", d: "↓", l: "←", r: "→" }[/^[lr]s[udlr]$/.test(c.id) ? c.id[2] : /^(up|down|left|right)$/.test(c.id) ? c.id[0] : ""];
  if (way) return (c.id.startsWith("ls") ? "L" : c.id.startsWith("rs") ? keyed.platform === "n64" ? "C" : "R" : "") + way;
  return { ls: "L●", rs: "R●" }[c.id] && !/3$/.test(c.label) ? { ls: "L●", rs: "R●" }[c.id] : c.label;
}
const consoles = () => { const v = visible().filter(p => p !== "pc"); return v.length ? v : Object.keys(NAMES).filter(p => p !== "pc"); };

function openKeys(platform) {
  const now = platform || waits.find(w => w.platform !== "pc")?.platform || keyed?.platform;
  keyed = { platform: consoles().includes(now) ? now : consoles()[0], data: null, at: "one", wait: null, all: false, said: "" };
  $("#keys").hidden = false;
  askKeys("show");
  hints();
}
function closeKeys() {
  keyed = null;
  $("#keys").hidden = true;
  api("keys", { do: "hide" }).catch(() => {});
  if (sheet) refresh();
  hints();
}
async function askKeys(what, args) {
  const k = keyed;
  try {
    const data = await api("keys", { do: what, platform: k.platform, ...args });
    if (keyed !== k) return false;
    k.data = data; k.said = data.note;
    drawKeys();
    return true;
  } catch (e) {
    if (keyed === k) { k.said = e.message; drawKeys(); }
    return false;
  }
}
function keysTurn(d) {
  const all = consoles();
  keyed.platform = all[(all.indexOf(keyed.platform) + d + all.length) % all.length];
  keyed.wait = null; keyed.all = false;
  askKeys("show");
}
// Asks for one button's key, or from here on for all.
function waitKey(id, all) {
  Object.assign(keyed, { wait: id, all: !!all, at: `c:${id}`, said: "" });
  drawKeys();
}
function stopWait() { keyed.wait = null; keyed.all = false; keyed.said = ""; drawKeys(); }
function nextKey() {
  const list = keyed.data.controls, i = list.findIndex(c => c.id === keyed.wait);
  if (keyed.all && list[i + 1]) return waitKey(list[i + 1].id, true);
  const done = keyed.all, note = keyed.said;
  stopWait();
  keyed.said = done ? "Done: every button was asked for" : note;
  if (done) keyed.at = "one";
  drawKeys();
}
async function giveKey(code) {
  if (keyed.busy) return;
  keyed.busy = true;
  const k = keyed, good = await askKeys("key", { button: k.wait, value: code });
  k.busy = false;
  if (good && keyed === k) nextKey();
}
const hits = {};
function hitKey(code) {
  const e = document.querySelector(`#keys [data-code="${code}"]`);
  if (!e) return;
  e.classList.add("hit");
  clearTimeout(hits[code]);
  hits[code] = setTimeout(() => e.classList.remove("hit"), 350);
}
// A key of the real keyboard. True: nobody else gets it.
function keysKey(e) {
  e.preventDefault();
  if (e.repeat && keyed.wait) return true;
  if (!keyed.data) return e.key !== "Escape";
  if (keyed.wait) {
    if (e.code === "Escape") stopWait();
    else { hitKey(e.code); giveKey(e.code === "Delete" ? "" : e.code); }
    return true;
  }
  hitKey(e.code);
  if (/^(Arrow|Enter|Escape|Page)/.test(e.code)) return false; // moves in this menu
  const c = keyed.data.controls.find(c => c.key === e.code);
  api("keys", { do: "press", platform: keyed.platform, value: e.code }).catch(() => {});
  $("#keys-said").words = c ? `${keyName(e.code)}  ·  ${c.label}` : "This key is free";
  return true;
}
const KEY_ACTIONS = [
  ["one", "Set all, one after another", () => waitKey(keyed.data.controls[0].id, true)],
  ["lights", "Lights", () => {
    const p = keyed.data.presets, i = p.findIndex(o => o[0] === keyed.data.lights);
    askKeys("lights", { value: p[(i + 1) % p.length][0] });
  }],
  ["all", "Use these keys for all consoles", () => askKeys("all")],
  ["reset", "As at the start", () => askKeys("reset")],
];
function drawKeys() {
  const { data: d, platform, wait } = keyed, box = $("#keys");
  if (!d) return;
  const tab = p => { const b = el("button", p === platform ? "on" : "", NAMES[p]); b.onclick = () => { keyed.platform = p; keyed.wait = null; keyed.all = false; askKeys("show"); }; return b; };
  const tabs = el("nav"); tabs.append(...consoles().map(tab));
  const who = el("div", "seats"); who.append(el("span", "", "Who plays with the keyboard?"), seatButtons(d.players, d.player, v => askKeys("player", { value: v })));
  const by = Object.fromEntries(d.controls.filter(c => c.key).map(c => [c.key, c]));
  const board = el("div", `keyboard ${d.lights}`);
  d.rows.forEach((codes, r) => {
    const row = el("div", "keyrow");
    let x = 0;
    codes.forEach((code, i) => {
      if (code === "PageUp" && r === 2) { const gap = el("i", "gap"); gap.style.flex = 1.25; row.append(gap); x += 1.25; }
      const c = by[code], k = el("button", `cap${c ? " used" : ""}${c?.breathes ? " breathes" : ""}${c && !c.breathes && Math.min(...c.color) > 170 ? " light" : ""}${c && c.id === wait ? " asked" : ""}`), w = r === 1 && code === "Enter" ? 1.5 : KEY_WIDTHS[code] || 1;
      k.dataset.code = code;
      k.style.flex = w;
      if (c) { k.style.setProperty("--c", c.color.join()); k.style.setProperty("--at", `${-3.6 * (1 - x / 16)}s`); }
      k.append(el("small", "", keyName(code), true), c && SIGNS[c.label] ? sign(c.label, "#fff") : el("b", "", c ? shortLabel(c) : "", true));
      k.onclick = () => {
        if (!code) return;
        if (keyed.wait) return giveKey(code);
        if (c) waitKey(c.id); else $("#keys-said").words = "Choose a button below first, then its key";
      };
      row.append(k);
      x += w;
    });
    board.append(row);
  });
  const chips = el("div", "chips");
  chips.append(...d.controls.map(c => {
    const b = el("button", `chip${wait === c.id ? " asked" : ""}`), dot = el("i");
    dot.style.background = `rgb(${c.color})`;
    b.dataset.at = `c:${c.id}`;
    b.append(SIGNS[c.label] ? sign(c.label, `rgb(${c.color})`) : dot, el("span", "", c.label), el("b", c.key ? "" : "none", c.key ? keyName(c.key) : "none", !!c.key));
    b.onclick = () => waitKey(c.id);
    return b;
  }));
  const acts = el("div", "acts");
  acts.append(...KEY_ACTIONS.map(([id, text, run]) => {
    const b = el("button", "", text);
    b.dataset.at = id;
    if (id === "lights") b.append(el("b", "", d.presets.find(p => p[0] === d.lights)[1]));
    b.onclick = run;
    return b;
  }));
  const asked = d.controls.find(c => c.id === wait), said = el("p"), head = el("div", "keyhead");
  said.id = "keys-said"; said.setAttribute("role", "status");
  if (asked) {
    const s = el("strong", "", asked.label);
    s.style.background = `rgb(${asked.color})`;
    if (SIGNS[asked.label]) s.prepend(sign(asked.label, "#fff"));
    said.append(el("span", "", keyed.said || "Press the key for"), s, el("small", "", keyed.all ? "Delete: no key. Escape: stop here" : "Delete: no key. Escape: leave it as it is"));
  } else said.words = keyed.said || d.why || "Choose a button below to change its key, or press any key to see what it does";
  head.append(el("h2", "", "Keyboard"), tabs);
  box.replaceChildren(head, who, board, said, chips, acts);
  markKeys();
}
// Numbers that only the mouse can choose: nobody takes another's place by accident with a controller.
function seatButtons(options, value, choose) {
  const box = el("span", "numbers");
  box.append(...options.map(([v, text]) => {
    const n = el("u", v === value ? "on" : "", /^\d$/.test(v) ? v : text);
    n.title = t(text);
    n.onclick = e => { e.stopPropagation(); if (e.isTrusted && v !== value) choose(v); };
    return n;
  }));
  return box;
}
const keySpots = () => [...document.querySelectorAll("#keys [data-at]")];
function markKeys() { keySpots().forEach(e => e.classList.toggle("on", e.dataset.at === keyed.at)); }
function moveKeys(dx, dy) {
  const all = keySpots(), now = all.find(e => e.dataset.at === keyed.at) || all[0], mid = e => { const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; };
  const [x, y] = mid(now);
  let best = null, least = Infinity;
  for (const e of all) {
    const [a, b] = mid(e), along = (a - x) * dx + (b - y) * dy, aside = Math.abs(dx ? b - y : a - x);
    if (e !== now && along > 4 && (!dx || aside < 8) && along + aside * 3 < least) least = along + aside * 3, best = e;
  }
  if (best) keyed.at = best.dataset.at, markKeys();
}
const keysInput = name => {
  if (!keyed.data) return name === "b" && closeKeys();
  if (keyed.wait) return name === "b" ? stopWait() : name === "x" && keyed.all ? nextKey() : null;
  ({
    left: () => moveKeys(-1, 0), right: () => moveKeys(1, 0), up: () => moveKeys(0, -1), down: () => moveKeys(0, 1),
    lb: () => keysTurn(-1), rb: () => keysTurn(1), b: closeKeys,
    a: () => keySpots().find(e => e.dataset.at === keyed.at)?.click(),
  })[name]?.();
};
