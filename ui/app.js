"use strict";
// The program answers at /api; opened as a plain file, the page shows demo.json.
const $ = s => document.querySelector(s);
const NAMES = { pc: "PC", ps1: "PlayStation", ps2: "PlayStation 2", ps3: "PlayStation 3", n64: "Nintendo 64", switch: "Nintendo Switch" };
// Those the player wants to see: System > Platforms.
const visible = () => Object.keys(NAMES).filter(p => !(ui.hidden || []).includes(p));
const about_ = p => (ui.platforms || []).find(c => c.id === p) || { engine: "Emulator", states: false };
const NEEDS = {
  "steam": "Protected by Steam: needs the Steam program",
  "maybe-steam": "Uses Steam features: may start without Steam",
  "ea-app": "Needs the EA app", "ubisoft": "Needs Ubisoft Connect", "rockstar": "Needs the Rockstar launcher",
  "anti-cheat": "Has anti-cheat: online play may not work",
};
const SORTS = ["name", "platform", "decade", "last played"];
let waits = [], last = null, every = [], games = [], shown = [], at = 0, platform = "all", sort = "name", view = "flow", menuAt = 0, open = null, busy = false;

const api = (path, args) => fetch(`api/${path}?${new URLSearchParams(args)}`).then(async r => {
  if (!r.ok) throw new Error(await r.text() || "Korogame did not answer");
  return r.json();
});
// Every text goes through t(), see ui/es.js. Names of games and songs are not in the list, so they stay as they are.
let lang = "en";
const exact = new Map(), inside = [];
for (const [en, es] of window.SPANISH || []) {
  if (!/\{\d?\}/.test(en)) { exact.set(en, es); continue; }
  inside.push([new RegExp(`^${en.split(/\{\d?\}/).map(p => p.replace(/[.*+?^$()|[\]\\{}]/g, "\\$&")).join("([^]*?)")}$`), es]);
}
inside.sort((a, b) => b[0].source.length - a[0].source.length); // the most exact one first
let titles = new Set();
const isTitle = text => titles.has(text) || text.includes(", ") && text.split(", ").every(p => titles.has(p));
function known(text) {
  if (isTitle(text)) return text;
  if (exact.has(text)) return exact.get(text);
  for (const [from, to] of inside) {
    const m = text.match(from);
    if (m) { let n = 0; return to.replace(/\{(\d?)\}/g, (_, i) => t(m[i ? +i : ++n])); }
  }
}
function t(text) {
  if (lang !== "es" || !text || typeof text !== "string" || !/[a-z]{2}/i.test(text)) return text;
  const whole = known(text);
  if (whole !== undefined) return whole;
  // Several texts in one: "PlayStation 2  ·  1999", or sentences.
  for (const by of ["  ·  ", ". ", ": "]) if (text.includes(by)) {
    const parts = text.split(by), out = parts.map(p => known(p) ?? known(`${p}.`)?.replace(/\.$/, ""));
    if (out.some(o => o !== undefined)) return out.map((o, i) => o ?? t(parts[i])).join(by);
  }
  if (ui.words && !/^(LB|RB|Start|ABC|Metro|Blades|Steam|Bluetooth|YouTube|(playstation|nintendo) ?.*|(DuckStation|PCSX2|RPCS3|Mupen64Plus|Eden).{0,20})$/i.test(text)) console.log(`no Spanish: ${text}`);
  return text;
}
Object.defineProperty(Element.prototype, "words", { set(text) { this.textContent = t(text || ""); } });
const el = (tag, cls, text, own) => { const e = Object.assign(document.createElement(tag), { className: cls || "" }); if (own) e.textContent = text || ""; else e.words = text; return e; };
function speak(to) {
  lang = to || "en";
  document.documentElement.lang = lang;
  for (const e of document.querySelectorAll("[data-t]")) e.words = e.dataset.t;
}
const decade = g => g.year ? Math.floor(g.year / 10) * 10 : null;
const key = g => g.title.toLowerCase().replace(/^(the|an?) /, "");
const group = g => sort === "platform" ? NAMES[g.platform] : sort === "decade" ? (decade(g) ? decade(g) + "s" : "Year unknown") : "";

function box(g, tag = "button") {
  const kind = g.tag || g.platform;
  const c = el(tag, `case ${kind}${g.cover && g.scan ? " scan" : ""}`);
  c.append(el("div", "band", NAMES[kind]), el("div", "art", g.title, true));
  if (g.cover) {
    const i = el("img");
    i.alt = ""; i.src = g.cover; i.onerror = () => i.remove();
    c.append(i);
  }
  return c;
}

function rebuild() {
  const keep = shown[at]?.id;
  shown = games.filter(g => platform === "all" || g.platform === platform).sort((a, b) =>
    (sort === "last played" ? played(a) - played(b) : sort === "platform" ? a.platform.localeCompare(b.platform) : sort === "decade" ? (decade(a) ?? 9999) - (decade(b) ?? 9999) : 0)
    || key(a).localeCompare(key(b), undefined, { numeric: true }));
  at = Math.max(0, shown.findIndex(g => g.id === keep));
  if (platform !== "all" && !visible().includes(platform)) platform = "all";
  $("#platforms").replaceChildren(...["all", ...visible()].map(p => {
    const b = el("button", p === platform ? "on" : "", p === "all" ? "All games" : NAMES[p]);
    b.onclick = () => { platform = p; rebuild(); };
    return b;
  }));
  const shelf = $("#shelf");
  shelf.className = view;
  let last = "";
  shelf.replaceChildren(...shown.flatMap((g, i) => {
    const c = box(g);
    c.dataset.i = i; c.tabIndex = -1;
    c.setAttribute("aria-label", `${g.title}, ${NAMES[g.platform]}`);
    c.onclick = () => i === at ? openDisc(g) : (at = i, place());
    const head = view === "grid" && group(g) !== last ? [el("h3", "", last = group(g))] : [];
    return [...head, c];
  }));
  if (!shown.length) shelf.append(Object.assign(el("div", "", "No games here yet"), { id: "empty" }));
  place();
}

function place() {
  for (const c of document.querySelectorAll("#shelf .case")) {
    const d = c.dataset.i - at, side = Math.sign(d), far = Math.abs(d);
    c.classList.toggle("on", !d);
    if (view === "flow") {
      c.style.transform = d ? `translateX(${side * (24 + far * 12)}vh) perspective(130vh) translateZ(-18vh) rotateY(${-side * 50}deg)` : "none";
      c.style.zIndex = 100 - far;
      c.style.opacity = far > 7 ? 0 : 1;
      c.style.visibility = far > 9 ? "hidden" : "";
    } else if (!d) c.scrollIntoView({ block: "nearest" });
  }
  const g = shown[at];
  $("#title").textContent = g ? g.title : "";
  $("#meta").words = g ? about(g) : "";
  hints();
}

const about = g => [NAMES[g.platform], g.year, g.region].filter(Boolean).join("  ·  ");

function hints() {
  back();
  document.body.classList.toggle("tunes", playing && !sheet);
  if (!playing || sheet) document.body.classList.remove("calm");
  const list = keysOpen() ? keyed.wait ? [["B", "Stop"]] : [["A", "Change"], ["LB RB", "Console"], ["B", "Back"]] : testing ? [["B", "Hold to leave"]] : typing() ? [["A", "Letter"], ["X", "Delete"], ["Y", "Space"], ["LB", "Capitals"], ["Start", "Done"], ["B", "Cancel"]] : sheet ? [["A", "Change"], ["B", "Back"]] : playing ? [["A", music?.playing ? "Pause" : "Resume"], ["LB RB", "Songs"], ["X", "Pictures"], ["Y", "Choose music"], ["B", "Back"]] : skinsOpen() ? [["A", "Use"], ["B", "Close"]] : coresOpen() ? [["A", "Select"], ...(building || !ready() ? [] : [["B", "Back"]])] : open ? [["A", "Select"], ["B", paused(open) ? "Korogame menu" : "Back"]]
    : screen === "home" ? [["A", "Select"], ["X", "Skins"], ["Y", "My games"], ["LB RB", "Section"], ["Start", "Cores"], ...(ui.session ? [] : [["F11", "Full screen"]])]
    : [["A", "Open"], ["B", "Home"], ["X", "Sort: " + sort], ["Y", view === "flow" ? "Icons" : "Cover flow"], ["LB RB", "Platform"]];
  $("#hints").replaceChildren(...list.map(([k, text]) => { const s = el("span", `key-${k.replace(" ", "-")}`); s.append(...k.split(" ").map(k => {
    const p = kit.own(`button-${k}`);
    return p ? Object.assign(el("img", "button"), { src: p, alt: k }) : el("b", k, k);
  }), t(text)); return s; }), nowPlaying(), el("div", "players"));
  drawPlayers();
}

function openDisc(g) {
  dropGuide();
  $("#work").hidden = true;
  open = g; menuAt = 0; busy = false;
  const d = $("#disc"), cd = el("div", "cd");
  if (g.cover) cd.style.backgroundImage = `url("${g.cover}")`;
  $("#case").replaceChildren(box(g, "div"));
  $("#platter").replaceChildren(cd);
  $("#menu h2").textContent = g.title;
  $("#menu p").textContent = about(g);
  $("#status").words = (g.needs || []).map(n => g.steam && /steam/.test(n) ? "Starts through Steam" : NEEDS[n]).join(". ");
  const p = paused(g), running = p && g.platform !== "pc", music = ui.music ? [["Music", showPlayer]] : [];
  const items = p && !running ? [["Continue", () => goOn(g)], ["Korogame menu", closeDisc], ...music, ["Quit game", () => quit(g)], ["Proton settings", () => act("settings", g)]]
    : running ? [["Continue", () => goOn(g)], ["Korogame menu", closeDisc], ...music, ...(about_(g.platform).states ? [["Save here", () => game("save", g)], ["Load last save", () => game("load", g)]] : []),
    ["Controllers", () => openSheet("pads")], ...(g.platform === "switch" ? [] : [["Restart", () => game("reset", g)]]), ["Quit game", () => quit(g, true)]] : [["Play", () => play(g)], [g.platform === "pc" ? "Proton settings" : `${about_(g.platform).engine} settings`, () => act("settings", g)],
    [g.platform === "pc" ? "Game environment" : g.platform === "ps2" ? "Save states and memory cards" : "Saved games and files", () => act("data", g)], ["Change cover", () => act("cover", g)]];
  actions(items);
  document.body.classList.add("menu");
  d.hidden = false; d.className = "";
  d.offsetWidth; // start the tray animation from its closed position
  d.className = p ? "paused" : "open";
  if (p) $("#status").words = p.frozen ? "Paused" : "Still running: this game is not paused";
  showStill(p);
  if (p) return;
  if (about_(g.platform).states) api("spot", { id: g.id }).then(({ time }) => {
    if (!time || open !== g || busy) return;
    const when = new Date(time).toLocaleString(lang, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
    actions([["Continue where you left", () => play(g, { sure: true, spot: true })], ["Play from the start", () => play(g)], ...items.slice(1)]);
    $("#status").words = `Left on ${when}`;
  }).catch(() => {});
  if (g.platform === "pc") api("running", { id: g.id }).then(yes => {
    if (!yes || open !== g || busy) return;
    $("#status").words = "This game is running in its own window";
    actions([["Go to the game", () => api("go-on", { id: g.id }).catch(e => say(e.message))], ["Stop game", () => quit(g)], ...items.slice(1)]);
  }).catch(() => {});
}
function actions(items) {
  menuAt = 0;
  $("#actions").replaceChildren(...items.map(([t, f], i) => {
    const b = el("button", "", t);
    b.onclick = f; b.onmouseenter = () => { menuAt = i; mark(); };
    return b;
  }));
  mark(); hints();
}
const mark = () => [...$("#actions").children].forEach((b, i) => b.classList.toggle("on", i === menuAt));
function closeDisc() { dropGuide(); open = null; busy = false; $("#disc").hidden = true; showStill(null); document.body.classList.remove("menu"); hints(); }
const act = (what, g) => openSheet(what, g.id);

async function game(what, g) {
  if (/^(save|load|reset)$/.test(what)) waits = waits.filter(p => p.id !== g.id); // these go back to the game
  await api("game", { do: what, id: g.id }).catch(e => { $("#status").words = e.message; });
}
// Called by the program: a console game ended.
const gone = {};
window.korogameSession = id => {
  waits = waits.filter(p => p.id !== id);
  const mine = open && open.id === id, why = mine ? failure : "";
  if (mine || !open) { waiting = false; failure = ""; }
  if (guiding?.g?.id === id && !gone[id]) return closeDisc(), drawHome();
  if (gone[id]) { gone[id](); delete gone[id]; } // the player ended it, and the menu that did so stays
  else if (why) { busy = false; $("#disc").className = "open"; $("#status").words = why; sound("error"); }
  else if (mine) closeDisc();
  drawHome();
};

// ---- Paused games. The program calls this when its picture is ready.
const paused = g => g && waits.find(p => p.id === g.id);
window.korogameStandby = async p => {
  waiting = false;
  const g = games.find(g => g.id === p.id);
  waits = [p, ...waits.filter(w => w.id !== p.id)];
  last = p;
  owner = p.player || deskPlayer();
  lastPlayer = owner || 1;
  // Whatever menu was open belongs to the time before the game.
  sheet = null; $("#sheet").hidden = true; closeSkins(); closePlayer(); $("#cores").hidden = true; busy = false;
  if (g && ui.guide) { closeDisc(); showStill(p); guiding = { g, away: "opening" }; } else if (g) openDisc(g);
  await stillReady;
  requestAnimationFrame(() => requestAnimationFrame(() => api("drawn", { n: p.still })));
  if (g && ui.guide) openGuide(g); else sound("open");
  drawHome();
};
let stillReady = Promise.resolve();
function showStill(p) {
  document.body.classList.toggle("dim", !!p);
  const i = $("#still");
  if (!p) { i.hidden = true; delete i.dataset.n; return; }
  if (i.dataset.n !== String(p.still)) {
    i.dataset.n = p.still;
    stillReady = new Promise(ok => { i.onload = ok; i.onerror = () => { i.hidden = true; ok(); }; i.src = `api/still?n=${p.still}`; });
  }
  i.hidden = false;
}
// The menu fades from the game's last picture, then the game itself takes its place.
async function goOn(g) {
  if (busy) return;
  busy = true;
  if (!guiding) {
    sound("close");
    $("#disc").classList.add("leave");
    await new Promise(r => setTimeout(r, 200));
  }
  if (g.platform !== "pc") { await game("resume", g); waits = waits.filter(p => p.id !== g.id); }
  else {
    try { await api("go-on", { id: g.id }); waits = waits.filter(p => p.id !== g.id); } catch (e) { busy = false; openDisc(g); return say(e.message); }
    await new Promise(r => setTimeout(r, 500)); // hidden behind the game by now
  }
  closeDisc();
  drawHome();
}
// ---- The Xbox button. With the player's own Xbox 360 files: the console's Guide (guide.js), over the paused game or
// over Korogame. Without them: back to the game that was paused last, or the music.
let xbox = null, guiding = null, asked = false; // guiding: { g, over, away, leaving }
const covered = () => !!sheet || playing || skinsOpen() || coresOpen() || !!testing;
const guideIn = () => guiding && !guiding.away;
async function openGuide(g, tab) {
  const mine = guiding = { g, over: !!g };
  asked = false;
  try { xbox ||= await XboxGuide.load(name => sound(`guide-${name}`)); } catch (e) { console.log(`guide: ${e.message}`); }
  if (guiding !== mine) return;
  if (!xbox) { ui.guide = false; guiding = null; return g ? openDisc(g) : guide(); }
  document.body.classList.add("guiding");
  const logo = Object.assign(el("img", "gamer"), { alt: "", src: `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100"><rect width="100" height="100" fill="#fff"/><path fill="#3f9c2f" d="M33 26h11v20l17-20h14L55 49l21 25H62L44 53v21H33z"/></svg>')}` });
  xbox.show($("#guide"), { words: t, tabs: guideTabs, music: () => ui.music && (music || {}), player: Math.min(4, lastPlayer), art: logo,
    time: new Date().toLocaleTimeString(lang, { hour: "numeric", minute: "2-digit" }), legend: { A: "Select", B: "Back", Y: "Korogame Home" }, controls: {
      toggle: () => music?.song ? tune("toggle") : away(() => openSheet("music")), prev: () => tune("prev"), next: () => tune("next"), stop: () => tune("pause").then(() => tune("seek", { number: -1e6 })),
      mode: () => tune("shuffle", { text: music?.shuffle ? "0" : "1" }), list: () => away(() => openSheet(music?.song ? "music-queue" : "music")),
      volume: d => tune("volume", { number: Math.min(1, Math.max(.001, (music?.volume ?? .8) + d)) }) } }, tab);
  if (ui.music) tune("state").catch(() => {});
  api("games-running").then(r => { if (guiding === mine && r.length !== waits.length) { mine.running = r.length; if (guideIn()) xbox.fill(); } }).catch(() => {});
}
// Something of Korogame opens in front of the Guide, which is there again afterwards.
async function away(open) {
  const mine = guiding;
  mine.away = "opening";
  await open();
  if (guiding !== mine) return;
  mine.away = true;
  $("#guide").hidden = covered();
  document.body.classList.toggle("guiding", !covered());
  back();
}
function back() {
  if (guiding?.away !== true || covered()) return;
  guiding.away = false;
  $("#guide").hidden = false;
  document.body.classList.add("guiding");
  xbox.fill();
}
function dropGuide() { if (!guiding) return; guiding = null; if (xbox) xbox.open = false; $("#guide").hidden = true; document.body.classList.remove("guiding"); }
// Folds it together, then does what was chosen.
async function leaveGuide(then) {
  if (!guiding || guiding.leaving) return;
  guiding.leaving = true;
  const mine = guiding;
  if (!$("#guide").hidden) await xbox.hide();
  if (guiding !== mine) return;
  if (guiding.g && then === goOn) return goOn(guiding.g);
  dropGuide();
  if (!open) showStill(null);
  hints();
  then?.();
}
const korogameHome = () => leaveGuide(() => { if (open) closeDisc(); goHome(); });
function guideTabs() {
  const g = guiding.g || games.find(g => waits.some(p => p.id === g.id)), p = paused(g), row = (text, run, more) => ({ text, run, ...more });
  const sheetRow = (text, name, id) => row(text, () => away(() => openSheet(name, id)));
  const console_ = g && g.platform !== "pc", keeps = console_ && about_(g.platform).states;
  // These go back to the game.
  const does = what => () => leaveGuide_(async () => { await api("game", { do: what, id: g.id }).catch(e => say(e.message)); waits = waits.filter(w => w.id !== g.id); });
  const running = Math.max(waits.length, guiding.running || 0), runs = { ...sheetRow("Running games", "running"), count: String(running) };
  const latest = every.length ? [...games].filter(x => played(x) < 1e6 && !waits.some(w => w.id === x.id)).sort((a, b) => played(a) - played(b)) : [];
  const open_ = x => row(x.title, () => leaveGuide(() => openDisc(x)), { own: true });
  return [
    [row("My games", () => leaveGuide(() => { if (open) closeDisc(); library("all", "name"); }), { count: String(games.length) }), row("Last played", () => leaveGuide(() => { if (open) closeDisc(); library("all", "last played"); })),
      ...(g ? [sheetRow("Game settings", "settings", g.id)] : []), sheetRow("Add a game", "add"), sheetRow("Save games", "saves"), row("Cores", () => away(showCores))],
    p ? [row(`Continue ${g.title}`, () => guiding.over ? leaveGuide(goOn) : leaveGuide(() => goOn(g))), ...(keeps ? [row("Save here", does("save")), row("Load last save", does("load"))] : []),
      ...(console_ && g.platform !== "switch" ? [row("Restart", does("reset"))] : []), row("Quit game", () => leaveGuide(() => { openDisc(g); quit(g, console_); })),
      runs, row("Korogame Home", korogameHome)]
      : [row("Korogame Home", korogameHome), ...(running ? [runs] : []), row("Open tray", () => leaveGuide(() => { if (open) closeDisc(); library("all", "name"); })), ...latest.slice(0, running ? 4 : 5).map(open_)],
    ui.music ? [row("Music player", () => away(showPlayer)), sheetRow("Your music", "music"), sheetRow("What comes next", "music-queue"), sheetRow("Played from YouTube", "music-recent")]
      : [row("Music player", () => say("The music player is missing. Build Korogame again to get it"))],
    [sheetRow("Controllers", "pads"), sheetRow("Bluetooth", "bluetooth"), sheetRow("Wi-Fi", "wifi"), sheetRow("Sounds", "sounds"), row("Skins", () => away(showSkins)), sheetRow("Settings", "general"),
      row(asked ? "Press again to close Korogame" : "Close Korogame", () => { if (asked) return api("window", { do: "quit" }); asked = true; xbox.fill(); })],
  ];
}
// Over the game's last picture until the game itself is there.
async function leaveGuide_(then) {
  if (busy || guiding.leaving) return;
  busy = guiding.leaving = true;
  await xbox.hide();
  await then();
  busy = false;
  closeDisc();
  drawHome();
}
function guideInput(name) {
  if (!xbox?.open || guiding.leaving) return;
  if (name === "b" && !xbox.sliding) return guide();
  if (name === "y") return sound("guide-btn_selectG"), korogameHome();
  if (name !== "a" && asked) asked = false, xbox.fill();
  const did = xbox.input(name);
  if (did) sound(`guide-${{ move: "btn_focusG", select: "btn_selectG", back: "btn_Back" }[did]}`);
}
let lastPlayer = 1;
// The menu of the Xbox button, or of Escape, obeys only the player who opened it. The mouse always works.
let owner = null, desk = "with", refusedAt = 0;
const deskPlayer = () => desk === "with" ? 1 : +desk || 0; // whose place the keyboard has; 0: nobody's
const ownedMenu = () => ui.guide ? !!guiding : playing || !!(open && paused(open));
// Everybody may again when that menu is closed, or when its player's controller is gone.
function strangers() {
  if (ownedMenu() && (owner === deskPlayer() || players.some(p => p.player === owner))) return false;
  owner = null;
  return true;
}
function refuse() {
  if (Date.now() - refusedAt < 3000 || sheet) return;
  refusedAt = Date.now();
  say(owner ? `Player ${owner} opened this menu` : "This menu was opened with the keyboard");
}
function guide() {
  if (ui.guide) {
    if (!guiding) return openGuide(null);
    if (guiding.leaving) return;
    if (guiding.away) { // whatever is in front of it goes too
      sheet = null; $("#sheet").hidden = true;
      guiding.away = "opening"; // not back again
      closeSkins(); closePlayer(); $("#cores").hidden = true;
      if (!open) document.body.classList.remove("menu");
    }
    return leaveGuide(guiding.over ? goOn : null);
  }
  const p = waits.find(p => p === last) || waits[0], g = p && games.find(g => g.id === p.id);
  if (g) { closePlayer(); goOn(g); }
  else if (playing) { if (sheet) leaveSheet(() => {}); closePlayer(); }
  else if (ui.music) showPlayer();
}
let quitting = "";
const closing = {};
// Ends a game. Most consoles keep the exact spot on the disk, unless `forget`. The program forces what does not end in time.
const end = (g, forget) => closing[g.id] ||= end_(g, forget).finally(() => { delete closing[g.id]; });
async function end_(g, forget) {
  const keeps = g.platform !== "pc" && about_(g.platform).states && !forget;
  say(keeps ? `Keeping your spot in ${g.title}` : "Closing the game");
  const slow = setTimeout(() => say("It does not answer. Korogame ends it by force in a moment"), 6000);
  if (g.platform === "pc") {
    quitting = g.id;
    await api("stop", { id: g.id }).catch(e => say(e.message));
  } else {
    if (forget) await api("forget-spot", { id: g.id }).catch(() => {});
    const ended = new Promise(ok => { gone[g.id] = ok; });
    await game(keeps ? "park" : "stop", g);
    await ended;
  }
  clearTimeout(slow);
  waits = waits.filter(p => p.id !== g.id);
  if (last?.id === g.id) last = null;
  if (guiding?.g === g) { guiding.g = null; guiding.over = false; showStill(null); } // nothing is behind the Guide any more
}
async function quit(g, forget) {
  actions([]);
  await end(g, forget);
  drawHome();
  if (open === g) g.platform === "pc" ? openDisc(g) : closeDisc();
}
// The menu with all games that run or are paused.
const gameOf = id => games.find(g => g.id === id) || every.find(g => g.id === id);
async function runningRow(key) {
  const g = gameOf(key.replace(/^(go|end):/, ""));
  if (key.startsWith("go:")) return g && leaveSheet(() => { openDisc(g); goOn(g); });
  const s = sheet;
  for (const x of key === "end-all" ? (await api("games-running")).map(r => gameOf(r.id)) : [g]) if (x) await end(x);
  drawHome();
  if (sheet !== s) return;
  await refresh();
  say("");
}
let failure = "", waiting = false; // for the first picture of a console game
// The emulator compiles shaders or the game's program before the first picture.
window.korogameProgress = p => {
  if (!open) return;
  const w = $("#work");
  w.max = p.total; w.value = p.done; w.hidden = p.done >= p.total;
  $("#status").words = `${p.text.replace(/[.\s]+$/, "")}: ${p.done} of ${p.total}${p.total > 200 ? ". Only the first start takes this long" : ""}`;
};
window.korogameError = text => { waiting = false; failure = `Could not start: ${text}`; if (open) $("#disc").className = "open", $("#status").words = failure; };

// Programs that must be there first. Known to run anyway: no question.
const LAUNCHERS = { "steam": "the Steam program", "ea-app": "the EA app", "ubisoft": "Ubisoft Connect", "rockstar": "the Rockstar launcher" };
// Before a PC game starts: its saved games from Windows. False: the player has to choose something first.
const savesDone = new Set();
let windowsAsked = false;
async function windowsSaves(g, start) {
  if (savesDone.has(g.id)) return true;
  const go = () => { openDisc(g); start(); }; // the usual menu again, not these questions
  const status = t => { $("#status").words = t; };
  const back = ["Back", () => openDisc(g)];
  const step = async (text, call) => { actions([]); status(text); try { await call(); } catch (e) { status(e.message); return actions([["Start anyway", () => { savesDone.add(g.id); go(); }], back]); } go(); };
  try {
    const w = await api("windows");
    if (w.state === "closed" && !windowsAsked) {
      status("Your saves from Windows can come along. The Windows partition is not open yet: it is only read, and the system asks for your password.");
      windowsAsked = true;
      actions([["Open the Windows partition", () => step("Opening the Windows partition", () => api("windows", { do: "open" }))], ["Not now", go],
        ["Never ask again", () => step("", () => api("windows", { do: "never" }))], back]);
      return false;
    }
    if (w.state !== "open") return true;
    status("Looking for saves in Windows");
    const c = await api("saves", { id: g.id });
    if (c.windows) {
      const when = t => t ? new Date(t).toLocaleString(lang, { dateStyle: "medium", timeStyle: "short" }) : "no date";
      status(`Windows and Korogame have different saves of this game.${w.asleep ? " Windows was not shut down completely, so its newest ones may be missing." : ""}`);
      actions([[`From Windows: ${when(c.windows)}`, () => step("Copying, with a backup of the ones here", async () => { await api("saves", { id: g.id, do: "take" }); savesDone.add(g.id); })],
        [`From here: ${when(c.here)}`, () => step("", async () => { await api("saves", { id: g.id, do: "keep" }); savesDone.add(g.id); })], back]);
      if (c.here > c.windows) { menuAt = 1; mark(); }
      return false;
    }
    if (c.copied) { status(`${c.copied} save files brought from Windows`); await new Promise(r => setTimeout(r, 1200)); }
  } catch (e) {
    status(`Saves from Windows: ${e.message}`);
    actions([["Start anyway", () => { savesDone.add(g.id); go(); }], back]);
    return false;
  }
  savesDone.add(g.id);
  return true;
}
let progressTimer = 0;
async function play(g, { sure, spot, beside } = {}) {
  if (busy || waiting) return;
  let now = waits;
  if (!beside) { // also those that run without being paused
    busy = true;
    now = await api("games-running").catch(() => waits);
    busy = false;
    if (open !== g) return;
  }
  const others = now.filter(p => p.id !== g.id), all = others.map(p => gameOf(p.id)).filter(Boolean), awake = x => now.some(r => r.id === x.id && r.paused === false);
  // Two games of one console cannot run at once: their emulator keeps its files for itself.
  const same = g.platform !== "pc" && all.find(x => x.platform === g.platform);
  const loses = list => list.filter(x => x.platform === "pc" || !about_(x.platform).states);
  if (same && loses([same]).length && !beside) {
    $("#status").words = `${same.title} is paused, and ${about_(same.platform).engine} runs one game at a time. What you did not save in it is lost when it closes.`;
    sound("error");
    return actions([[`Back to ${same.title}`, () => openDisc(same)], ["Quit it and play this", async () => { actions([]); await end(same); if (open === g) play(g, { sure, spot }); }], ["Back", () => openDisc(g)]]);
  }
  const rest = all.filter(x => x !== same);
  if (rest.length && !beside) {
    const { text } = await api("room").catch(() => ({})), lost = loses(rest), one = rest.length === 1;
    if (open !== g) return;
    $("#status").words = [...[["paused", rest.filter(x => !awake(x))], ["still running", rest.filter(awake)]].filter(l => l[1].length).map(([word, l]) => `${l.map(x => x.title).join(", ")}: ${word}`), text && `${text}: this game may run badly`, lost.length && `What you did not save in ${lost.map(x => x.title).join(", ")} is lost when you quit`].filter(Boolean).join(". ");
    return actions([[one ? "Leave it in the background and play this" : "Leave them in the background and play this", () => play(g, { sure, spot, beside: true })],
      [one ? "Quit it and play this" : "Quit them all and play this", async () => { actions([]); for (const x of rest) await end(x); if (open === g) play(g, { sure, spot, beside: true }); }],
      ...(one ? [] : [["Choose which ones to close", () => openSheet("running")]]),
      ...rest.slice(0, 3).map(x => [`Back to ${x.title}`, () => openDisc(x)]), ["Back", () => openDisc(g)]]);
  }
  const missing = g.works ? [] : (g.needs || []).filter(n => !(g.steam && n === "steam" || g.ubisoft && n === "ubisoft")).map(n => LAUNCHERS[n]).filter(Boolean);
  if (missing.length && !sure) {
    $("#status").words = `This copy asks for ${missing.join(" and ")}, which Korogame does not have. It will probably stop with an error${g.needs.includes("anti-cheat") ? ", and its anti-cheat may refuse Linux" : ""}.`;
    sound("error");
    return actions([...(g.needs.includes("steam") ? [["Set up Steam", () => openSheet("steam")]] : []), ["Start anyway", () => play(g, { sure: true, spot, beside })], ["Back", () => openDisc(g)]]);
  }
  if (g.platform === "pc" && !await windowsSaves(g, () => play(g, { sure, spot, beside }))) return;
  if (open !== g) return;
  busy = true; failure = "";
  try {
    if (g.steam) {
      const s = await api("steam", { id: g.id });
      $("#status").words = !s.library ? "Steam restarts once, so that it finds this game and its DLC" : s.signed_in ? "" : s.running ? "Waiting for Steam: sign in to its window" : "Starting Steam. The first time, it asks you to sign in";
      if (!s.signed_in || !s.library) await api("steam", { do: "ready", id: g.id });
    }
    if (same) await end(same);
    sound("close");
    $("#disc").className = "closed";
    $("#status").words = "Reading disc";
    clearInterval(progressTimer);
    progressTimer = setInterval(() => api("progress").then(({ text }) => { if (busy && text) $("#status").words = text; }), 700);
    await Promise.all([api("play", { id: g.id, ...(spot && { spot: 1 }) }), new Promise(r => setTimeout(r, 1800))]);
    $("#status").words = "";
    recent = [g.id, ...recent.filter(id => id !== g.id)];
    if (g.platform === "pc" && !await api("running", { id: g.id })) busy = false, open === g && openDisc(g); // over already
    else if (g.platform === "pc") { // it has its own window, which comes to the front by itself
      $("#disc").className = "open";
      $("#status").words = "The game is starting. Its window opens in a moment";
      actions([["Go to the game", () => api("go-on", { id: g.id }).catch(e => say(e.message))], ["Stop game", () => quit(g)], ["Back", closeDisc]]);
    }
    else waiting = !failure;
  } catch (e) {
    sound("error");
    $("#disc").className = "open";
    $("#status").words = `Could not start: ${e.message}`;
  }
  clearInterval(progressTimer);
  busy = false;
  if (failure) $("#disc").className = "open", $("#status").words = failure;
}

function step(d) {
  if (open) menuAt = Math.min(Math.max(menuAt + d, 0), $("#actions").children.length - 1), mark();
  else if (shown.length) at = Math.min(Math.max(at + d, 0), shown.length - 1), place();
}
const columns = () => view === "grid" ? getComputedStyle($("#shelf")).gridTemplateColumns.split(" ").length : 1;
// The program turns controller buttons into the same names.
const route = name => name === "guide" ? testing || keysOpen() || guide() : keysOpen() ? keysInput(name) : guideIn() ? guideInput(name) : testing ? null : typing() ? boardInput(name) : sheet ? sheetInput(name) : playing ? playerInput(name) : skinsOpen() ? skinInput(name) : coresOpen() ? coreInput(name) : screen === "home" && !open ? homeInput(name) : ({
  left: () => open || step(-1), right: () => open || step(1),
  up: () => step(open ? -1 : -columns()), down: () => step(open ? 1 : columns()),
  a: () => open ? $("#actions").children[menuAt].click() : shown[at] && openDisc(shown[at]),
  b: () => open ? busy || closeDisc() : goHome(),
  x: () => { if (!open) { sort = SORTS[(SORTS.indexOf(sort) + 1) % SORTS.length]; rebuild(); } },
  y: () => { if (!open) { view = view === "flow" ? "grid" : "flow"; rebuild(); } },
  start: () => open || showCores(),
  lb: () => turn(-1), rb: () => turn(1),
})[name]?.();
// Every button goes through here, so each skin gets the same sounds without doing anything.
const place3 = () => [screen, open?.id, sheet?.name, !!sheet?.browse, skinsOpen(), coresOpen(), playing, view, sort].join();
const spot = () => [where, chosen[homeList[where]?.id], at, platform, menuAt, sheet?.at, skinAt, coreAt, keyAt].join();
window.korogameInput = (name, player) => {
  if (player) lit(player);
  const who = player || deskPlayer();
  if (owner !== null && !strangers() && who !== owner) return refuse();
  lastPlayer = who || lastPlayer;
  if (name === "guide" && !ownedMenu()) owner = who;
  if (!$("#boot").hidden) return endBoot();
  const page = where, a = place3(), b = spot(), tray = open;
  const own = ui.guide && (guideIn() || name === "guide");
  route(name);
  if (own) return; // the Guide has its own sounds
  if (where !== page) sound(where > page ? "blade-right" : "blade-left");
  else if (name === "a") sound(open && !tray ? "open" : "select");
  else if (place3() !== a) sound(name === "b" || name === "start" && !coresOpen() ? "back" : "select");
  else if (name === "b" && sheet) sound("back");
  else if (spot() !== b) sound(/^(left|right|up|down)$/.test(name) ? `move-${name}` : "move");
};
addEventListener("click", e => {
  if (!e.isTrusted || !e.target.closest("button")) return; // buttons pressed by a controller already sounded
  sound(where !== clickWhere ? where > clickWhere ? "blade-right" : "blade-left" : "select");
});
let clickWhere = 0;
addEventListener("mousedown", () => { clickWhere = where; }, true);
let lastMove = 0;
function sound(name) {
  if (!ui.sound || window.KOROGAME_DEMO) return;
  if (name.startsWith("move") && Date.now() - lastMove < 45) return; // a held direction
  lastMove = Date.now();
  api("sound", { skin: skin || FIRST_SKIN, name, volume: ui.sound }).catch(() => {});
}
window.korogameFocus = on => document.body.classList.toggle("asleep", !on);

// ---- The start: rings of light that meet in one ball. Any button skips it.
let bootTimer = 0;
function boot() {
  $("#boot").className = "";
  sound("start");
  bootTimer = setTimeout(endBoot, ui.startSound && ui.sound !== 0 ? 5000 : 3500); // the sound fades out after five seconds
}
function endBoot() {
  clearTimeout(bootTimer);
  const b = $("#boot");
  if (b.hidden || b.className === "end") return;
  b.className = "end";
  if (ui.padRefused) say(PAD_HELP);
  if (homeList.length) drawHome(); // its items arrive as the start leaves
  setTimeout(() => { b.hidden = true; }, 450);
}
function turn(d) {
  const all = ["all", ...visible()];
  if (!open) platform = all[(all.indexOf(platform) + d + all.length) % all.length], rebuild();
}
const KEYS = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down", Enter: "a", Escape: "b", Backspace: "b", x: "x", y: "y", c: "start", PageUp: "lb", PageDown: "rb" };
addEventListener("keydown", e => {
  if (sheet && sheet.edit) { // typing
    if (e.key === "Enter" || e.key === "Escape") { e.preventDefault(); endEdit(e.key === "Enter"); }
    return;
  }
  if (keysOpen() && keysKey(e)) return;
  if (testing) { if (e.key === "Escape") closeTester(); return; }
   if (KEYS[e.key]) { e.preventDefault(); korogameInput(KEYS[e.key]); } });
addEventListener("wheel", e => { if (view === "flow" && screen === "library" && !open && !sheet && !coresOpen()) step(Math.sign(e.deltaY)); });

// ---- Cores: what runs the games. Shown at the start until every core is ready.
let cores = [], coreAt = 0, building = null, queue = [], newest = {};
const LINES = 400; // on screen; the whole output is in the log files
const coresOpen = () => !$("#cores").hidden;
const shownCores = () => cores.filter(c => visible().includes(c.id));
// One core is enough to play; the others can be built any time.
const ready = () => cores.some(c => c.ready);

function showCores() {
  $("#cores").hidden = false;
  document.body.classList.add("menu");
  coreAt = 0;
  drawCores();
  api("latest").then(v => { newest = v; drawCores(); }).catch(() => {}); // offline: no update offered
}
function hideCores() {
  $("#cores").hidden = true;
  document.body.classList.remove("menu");
  hints();
}
function drawCores() {
  const button = (text, run) => { const b = el("button", "", text); b.onclick = run; return b; };
  const missing = shownCores().filter(c => !c.ready);
  const all = el("div", "all");
  if (building) all.append(button("Stop", () => { queue = []; api("build-stop"); }));
  else {
    if (ready()) all.append(button("Go to Korogame", hideCores));
    if (missing.length > 1) all.append(button("Build all cores", () => { queue = missing.slice(1); build(missing[0]); }));
  }
  $("#core-list").replaceChildren(all, ...shownCores().map(c => {
    const now = building === c.id, next = queue.some(q => q.id === c.id);
    const card = el("article", `core ${c.id}${c.ready && !now ? " ready" : ""}${now ? " now" : ""}`);
    card.append(el("h3", "", c.name), el("p", "", now ? "Building" : next ? "Next" : c.ready ? c.missing ? `${c.engine} ${c.version}  ·  Needs files from your console` : `${c.engine} ${c.version}  ·  Ready` : `${c.engine}  ·  Not built yet`));
    if (!building) {
      const update = c.ready && newest[c.id] && newest[c.id] !== c.version;
      if (update) card.append(button(`Update to ${newest[c.id]}`, () => build(c, { version: newest[c.id] })));
      if (c.missing) card.append(button("Import files", () => { hideCores(); openSheet(`import-${c.id}`); }));
      card.append(button(c.ready ? "Rebuild from scratch" : "Build", () => build(c, c.ready ? { version: c.version, clean: 1 } : {})));
    }
    return card;
  }));
  markCores(); hints();
}
const coreButtons = () => [...document.querySelectorAll("#core-list button")];
function markCores() {
  const all = coreButtons();
  coreAt = Math.min(Math.max(coreAt, 0), all.length - 1);
  all.forEach((b, i) => { b.classList.toggle("on", i === coreAt); if (i === coreAt) b.scrollIntoView({ block: "nearest" }); });
}
const coreInput = name => ({
  up: () => { coreAt--; markCores(); }, down: () => { coreAt++; markCores(); },
  a: () => $("#flash").hidden ? coreButtons()[coreAt]?.click() : endFlash(),
  b: () => building || !ready() || hideCores(), start: () => building || !ready() || hideCores(),
})[name]?.();

async function build(core, args = {}) {
  building = core.id;
  coreAt = 0;
  began = Date.now();
  $("#log").replaceChildren();
  progress(0, "");
  $("#step").words = `Starting the ${core.name} core`;
  $("#console").className = "";
  drawCores();
  try { await api("build", { core: core.id, ...args }); } catch (e) { failed(e.message); }
}
let began = 0, counted = "";
function progress(part, text) {
  $("#bar i").style.width = `${part * 100}%`;
  counted = text;
  clock();
}
// The time keeps moving during silent downloads, so it never looks frozen.
function clock() {
  const s = Math.floor((Date.now() - began) / 1000);
  $("#count").words = [counted, building && `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`].filter(Boolean).join("  ·  ");
}
setInterval(() => building && clock(), 1000);
function failed(text) {
  building = null; queue = [];
  $("#console").className = "failed";
  $("#step").words = text;
  drawCores();
}
// Called by the program: {lines: [[text, replaces the line before]...]} and at the end {done, error}.
window.korogameBuild = m => {
  const log = $("#log");
  // Follow the end, unless someone scrolled up to read.
  const follow = log.scrollHeight - log.scrollTop - log.clientHeight < 80;
  for (const [text, replace] of m.lines || []) {
    if (replace && log.lastChild?.over) log.lastChild.remove();
    const line = el("div", /\berror\b:/.test(text) ? "bad" : text.startsWith("==>") ? "step" : "", text);
    line.over = replace;
    log.append(line);
    if (text.startsWith("==>")) { $("#step").words = text.slice(4); progress(0, ""); }
    const n = text.match(/^\[(\d+)\/(\d+)\]/), p = text.match(/([\d.]+)%\s*$/);
    if (n) progress(n[1] / n[2], `${n[1]} / ${n[2]}`);
    else if (p) progress(p[1] / 100, `${p[1]}%`);
  }
  while (log.childElementCount > LINES) log.firstChild.remove();
  if (follow) log.scrollTop = log.scrollHeight;
  if (!m.done) return;
  if (m.error) return failed(m.error);
  const id = building;
  api("cores").then(list => {
    cores = list; building = null;
    const c = cores.find(c => c.id === id);
    if (!c.ready) return failed(`The ${c.name} core finished, but something is missing`);
    progress(1, "Done");
    flash(c);
    const next = queue.shift();
    if (next) build(next); else drawCores();
    api("scan").then(korogameLoad).catch(() => {});
  });
};
let flashTimer = 0;
function flash(c) {
  const f = $("#flash");
  f.querySelector("h2").words = `${c.name} core ready`;
  f.querySelector("p").textContent = `${c.engine} ${c.version}`;
  f.hidden = true; f.offsetWidth; f.hidden = false; // starts the flash again
  sound("ready");
  clearTimeout(flashTimer);
  flashTimer = setTimeout(endFlash, 4200);
}
function endFlash() {
  $("#flash").hidden = true;
  $("#log").scrollTop = $("#log").scrollHeight;
}

// ---- Home: every skin draws the same sections, see skins/README.md.
const FIRST_SKIN = "metro";
const ICONS = { // white shapes in a 24x24 square
  save: '<path d="M4 4h13l3 3v13H4zm3 1.5V10h9V5.5h-2.500V9h-2V5.500zM7 13v5.500h10V13z" fill-rule="evenodd"/>',
  disc: '<path fill-rule="evenodd" d="M12 1.500a10.500 10.500 0 1 0 0 21 10.500 10.500 0 0 0 0-21zM12 7.700a4.300 4.300 0 1 1 0 8.600 4.300 4.300 0 0 1 0-8.600z"/><circle cx="12" cy="12" r="2"/>',
  grid: '<path d="M3 3h8v8H3zM13 3h8v8h-8zM3 13h8v8H3zM13 13h8v8h-8z"/>',
  clock: '<path fill-rule="evenodd" d="M12 3.500a8.500 8.500 0 1 0 0 17 8.500 8.500 0 0 0 0-17zM12 5.300a6.700 6.700 0 1 1 0 13.400 6.700 6.700 0 0 1 0-13.400z"/><path d="M11 7.500h1.800v4.300h3.900v1.800H11z"/>',
  chip: '<path fill-rule="evenodd" d="M6 6h12v12H6zM9 9v6h6V9z"/><path d="M8 2.500h1.800V5H8zM14.200 2.500H16V5h-1.800zM8 19h1.800v2.500H8zM14.200 19H16v2.500h-1.800zM2.500 8H5v1.800H2.500zM2.500 14.200H5V16H2.500zM19 8h2.500v1.800H19zM19 14.200h2.500V16H19z"/>',
  brush: '<path d="M20.800 3.200c.8.8.5 1.900-.3 3l-7.300 8.300-3.700-3.700 8.300-7.300c1.100-.8 2.200-1.100 3-.3zM8.300 12l3.700 3.700c.3 3.300-2.700 5.300-9 4.800 1.700-1 1.900-2.200 2.200-4.300.3-2.300 1.500-3.800 3.100-4.200z"/>',
  window: '<path d="M3 3h7v2.500H5.500V10H3zM14 3h7v7h-2.500V5.500H14zM18.500 14H21v7h-7v-2.500h4.500zM3 14h2.500v4.500H10V21H3z"/>',
  globe: '<path fill-rule="evenodd" d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm0 2a8 8 0 1 1 0 16 8 8 0 0 1 0-16z"/><path d="M11 4h2v16h-2zM4 11h16v2H4z"/>',
  note: '<path d="M9 4.500 20 2v13.800a3.300 3.300 0 1 1-2.200-3.100V6.800L11.200 8.300v9.400A3.300 3.300 0 1 1 9 14.600z"/>',
  power: '<path d="M10.800 2.500h2.400V12h-2.400z"/><path d="M7.200 5.300 8.600 7.200a6 6 0 1 0 6.800 0l1.400-1.900a8.400 8.400 0 1 1-9.600 0z"/>',
  plus: '<path d="M10.300 3h3.400v7.300H21v3.400h-7.300V21h-3.400v-7.300H3v-3.400h7.300z"/>',
  pad: '<path fill-rule="evenodd" d="M7 6.500c1.200 0 1.800.8 5 .8s3.800-.8 5-.8c3.200 0 5 6.500 5 9.700 0 1.900-1 2.800-2.200 2.800-2.300 0-3-3.500-5.300-3.500h-5C7.200 15.500 6.500 19 4.200 19 3 19 2 18.100 2 16.200c0-3.200 1.800-9.700 5-9.700zM7.300 9v1.500H5.800V12h1.500v1.500h1.500V12h1.500v-1.500H8.800V9zM16.500 8.700a1.100 1.100 0 1 0 0 2.200 1.100 1.100 0 0 0 0-2.200zM16.500 11.700a1.100 1.100 0 1 0 0 2.200 1.100 1.100 0 0 0 0-2.200z"/>',
};
let ui = {}, skins = [], skin = null, recent = [], screen = "home", homeList = [], where = 0;
const chosen = {}, loaded = {}; // the chosen item of each section; skins that were loaded
const played = g => { const i = recent.indexOf(g.id); return i < 0 ? 1e6 : i; };
const skinsOpen = () => !$("#skins").hidden;

const kit = {
  player: () => ui.player || "Player",
  facts: () => [["Games", games.length], ["Played", recent.length], ["Cores", ready() ? "Ready" : "Not built"]],
  // Pictures from the player's own console, see skins/README.md.
  original: name => { const f = (ui.original || []).find(f => f.replace(/\.[a-z]+$/, "") === name); return f && `original/${f}`; },
  // One that belongs to the skin in use comes first.
  own: name => kit.original(`${skin}-${name}`) || kit.original(name),
  el, box: g => box(g, "div"), go: i => go(i),
  icon(name) {
    const i = el("img", "icon");
    i.alt = "";
    i.src = kit.own(`icon-${name}`) || "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="240" height="240" viewBox="0 0 24 24" fill="#fff">${ICONS[name] || ICONS.disc}</svg>`);
    return i;
  },
  item(section, it, cls) {
    const b = el("button", cls);
    b.dataset.section = section.id; b.dataset.item = it.id;
    if (it.game && it.game.cover) {
      const p = el("img", "pic");
      p.alt = ""; p.src = it.game.cover; p.onerror = () => p.remove();
      b.append(p);
    }
    b.append(kit.icon(it.icon), el("span", "text", it.text), el("span", "sub", it.sub));
    const active = () => homeList[where].id === section.id;
    b.onmouseenter = () => { if (active()) choose(it.id); };
    b.onclick = () => { if (!active()) go(homeList.indexOf(section)); choose(it.id); it.run(); };
    return b;
  },
};
window.korogame = { skin: (id, s) => { loaded[id] = s; } };

// Last played first, then the platforms take turns.
function mixed(list) {
  const turn = {}, rank = new Map(list.map(g => [g, recent.includes(g.id) ? played(g) - 1e6 : turn[g.platform] = (turn[g.platform] ?? -1) + 1]));
  return [...list].sort((a, b) => rank.get(a) - rank.get(b));
}
const PAD_HELP = "Your Xbox controller is connected, but Linux cannot read it. In a terminal: korogame-build controller";
function sections() {
  const list = [...games].sort((a, b) => played(a) - played(b) || !a.cover - !b.cover || key(a).localeCompare(key(b)));
  const last = list.find(g => recent.includes(g.id)), stopped = list.filter(paused);
  const item = g => ({ id: g.id, text: g.title, sub: [about(g), ...(g.works ? [] : (g.needs || []).filter(n => LAUNCHERS[n]).map(n => g.steam && n === "steam" ? "Starts through Steam" : g.ubisoft && n === "ubisoft" ? "Signs in to Ubisoft Connect" : `Needs ${LAUNCHERS[n].replace("the ", "")}`))].join("  ·  "), icon: "disc", game: g, run: () => openDisc(g) });
  const shelf = (id, text, p, by, icon) => ({ id, text, sub: `${games.filter(g => id === "recent" ? recent.includes(g.id) : p === "all" || g.platform === p).length} games`, icon, run: () => library(p, by) });
  const core = c => ({ id: "core", text: `${c.name} core`, sub: c.ready ? `${c.engine} ${c.version}` : "Not built yet", icon: "chip", run: showCores });
  return [
    { id: "home", name: "Home", items: [
      ...stopped.map((g, i) => ({ ...item(g), id: i ? g.id : "tray", text: i ? g.title : "Continue", sub: i ? "Paused" : `${g.title}  ·  Paused`, tray: !i })),
      stopped.length ? { id: "open", text: "Open tray", sub: "Choose a game", icon: "disc", run: () => library("all", "name") }
        : last ? { ...item(last), id: "tray", text: "Open tray", sub: last.title, tray: true } : { id: "tray", text: "Open tray", sub: "Choose a game", icon: "disc", tray: true, run: () => library("all", "name") },
      shelf("all", "My games", "all", "name", "grid"), shelf("recent", "Last played", "all", "last played", "clock"),
      ...mixed(list).filter(g => !stopped.includes(g)).slice(0, 6 - stopped.length).map(item)] },
    ...visible().map(p => ({ id: p, name: NAMES[p], items: [
      shelf("all", p === "pc" ? "All PC games" : "All games", p, "name", "grid"), p === "pc" ? { id: "add", text: "Add a game", sub: "Portable or already installed", icon: "plus", run: () => openSheet("add") }
        : { id: "settings", text: `${about_(p).engine} settings`, sub: `For all ${NAMES[p]} games`, icon: "pad", run: () => openSheet(p) },
      ...(p !== "pc" && about_(p).imports ? [{ id: "import", text: "Import files", sub: cores.find(c => c.id === p)?.missing ? "Something is still missing" : "Everything is here", icon: "chip", run: () => openSheet(`import-${p}`) }] : []),
      ...(p !== "pc" && !list.some(g => g.platform === p) ? [{ id: "add", text: "Add games", sub: "A folder with your games", icon: "plus", run: () => openSheet("add") }] : []),
      ...cores.filter(c => c.id === p).map(core), ...list.filter(g => g.platform === p).slice(0, 6).map(item)] })),
    // At most ten: the Blades skin has room for that many.
    { id: "system", name: "System", items: [
      { id: "cores", text: "Cores", sub: ready() ? "Everything is ready" : "Something is not built yet", icon: "chip", run: showCores },
      { id: "skins", text: "Skins", sub: skins.find(s => s.id === skin)?.name || "", icon: "brush", run: showSkins },
      ...(ui.music ? [{ id: "music", text: "Music", sub: music?.song ? music.song.title : "Your music and YouTube", icon: "note", run: showPlayer }] : []),
      { id: "pads", text: "Controllers", sub: ui.padRefused ? "One is connected, but Linux cannot read it" : players.length ? `${players.length} connected. Test, order, Bluetooth` : "Test, order, Bluetooth", icon: "pad", run: () => { openSheet("pads").then(() => ui.padRefused && say(PAD_HELP)); } },
      { id: "bluetooth", text: "Bluetooth", sub: "Connect a controller", icon: "pad", run: () => openSheet("bluetooth") },
      { id: "wifi", text: "Wi-Fi", sub: "Networks and passwords", icon: "globe", run: () => openSheet("wifi") },
      { id: "saves", text: "Save games", sub: "Export, import, and saves from Windows", icon: "save", run: () => openSheet("saves") },
      { id: "add", text: "Add a game", sub: "PC, Steam or a console", icon: "plus", run: () => openSheet("add") },
      { id: "general", text: "Settings", sub: "Sounds, language, platforms, Steam", icon: "window", run: () => openSheet("general") },
      { id: "quit", text: "Close Korogame", sub: ui.session ? "Back to the login screen" : "Back to the desktop", icon: "power", run: () => api("window", { do: "quit" }) }] },
  ];
}
function drawHome() {
  if (!loaded[skin]) return;
  homeList = sections();
  try {
    $("#home").replaceChildren();
    loaded[skin].mount($("#home"), homeList, kit);
    tick();
    showHome();
  } catch (e) { skinFailed(skin, e.message); }
}
function showHome() {
  const s = homeList[where];
  if (!s) return;
  if (!s.items.some(i => i.id === chosen[s.id])) chosen[s.id] = s.items[0].id;
  document.querySelectorAll("#home [data-item]").forEach(b => b.classList.toggle("on", b.dataset.section === s.id && b.dataset.item === chosen[s.id]));
  loaded[skin].show($("#home"), where, s.items.find(i => i.id === chosen[s.id]), kit);
  hints();
}
const choose = id => { if (chosen[homeList[where].id] !== id) chosen[homeList[where].id] = id, showHome(); };
function go(i) { if (i >= 0 && i < homeList.length) where = i, showHome(); }
function goHome() { screen = "home"; $("#library").hidden = true; $("#home").hidden = false; drawHome(); hints(); }
function library(p, by) {
  platform = p; sort = by; screen = "library";
  $("#home").hidden = true; $("#library").hidden = false;
  at = 0; shown = [];
  rebuild();
}
// Moves to the nearest item on that side, wherever the skin put it.
function move(x, y) {
  const all = [...document.querySelectorAll(`#home [data-section="${homeList[where]?.id}"]`)], from = all.find(b => b.classList.contains("on"));
  if (!from) return;
  const middle = b => { const r = b.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2, r.width, r.height]; };
  const [fx, fy, fw, fh] = middle(from);
  let best = null, least = Infinity, far = null, most = 0;
  for (const b of all) {
    const [bx, by, bw, bh] = middle(b), ahead = (bx - fx) * x + (by - fy) * y;
    // Up from the top arrives at the bottom of the same column, and back.
    if (y && -ahead > most && Math.abs(bx - fx) < (fw + bw) / 2) most = -ahead, far = b;
    // The edges must be beyond each other, or it is not on that side.
    if (b === from || ahead < (x ? fw + bw : fh + bh) / 2 - 4) continue;
    const aside = x ? Math.max(0, Math.abs(by - fy) - fh / 2) : Math.max(0, Math.abs(bx - fx) - fw / 2);
    const cost = ahead + aside * 3;
    if (cost < least) least = cost, best = b;
  }
  if (best) choose(best.dataset.item); else if (x) go(where + x); else if (far) choose(far.dataset.item);
}
const homeInput = name => ({
  left: () => move(-1, 0), right: () => move(1, 0), up: () => move(0, -1), down: () => move(0, 1),
  lb: () => go((where + homeList.length - 1) % homeList.length), rb: () => go((where + 1) % homeList.length),
  a: () => homeList[where]?.items.find(i => i.id === chosen[homeList[where].id])?.run(),
  b: () => go(0), x: showSkins, y: () => library("all", sort), start: showCores,
})[name]?.();

async function useSkin(id) {
  try {
    const s = skins.find(s => s.id === id);
    if (!s) throw new Error("it is not installed");
    if (s.api !== 1) throw new Error("it was made for another version of Korogame");
    const load = (tag, args) => new Promise((ok, no) => {
      const e = Object.assign(document.createElement(tag), args);
      e.onload = () => ok(e); e.onerror = () => no(new Error(`${args.src || args.href} could not be loaded`));
      document.head.append(e);
    });
    const css = await load("link", { rel: "stylesheet", href: `skins/${id}/skin.css` });
    document.querySelectorAll("link.skin").forEach(l => l.remove());
    css.className = "skin";
    if (!loaded[id]) await load("script", { src: `skins/${id}/skin.js` });
    if (!loaded[id]) throw new Error("its skin.js has an error");
    skin = id;
    document.body.dataset.skin = id;
    $("#home").style.background = "";
    drawHome();
    return skin === id;
  } catch (e) { return skinFailed(id, e.message); }
}
function skinFailed(id, why) {
  const text = `The skin “${id}” does not work: ${why}`;
  console.log(text);
  $("#skin-note").words = text;
  delete loaded[id];
  return id === FIRST_SKIN ? false : useSkin(FIRST_SKIN).then(() => false);
}
let skinAt = 0;
function showSkins() {
  $("#skins").hidden = false;
  $("#skin-note").words = "";
  skinAt = Math.max(0, skins.findIndex(s => s.id === skin));
  drawSkins();
  api("skins").then(list => { skins = list; drawSkins(); });
}
function drawSkins() {
  $("#skin-list").replaceChildren(...skins.map((s, i) => {
    const b = el("button", i === skinAt ? "on" : "");
    b.append(el("strong", "", (s.name || s.id) + (s.id === skin ? " (in use)" : "")), el("span", "", s.about));
    b.onclick = async () => {
      skinAt = i;
      $("#skin-note").words = "";
      if (await useSkin(s.id)) { api("ui", { skin: s.id }); sound("blade-right"); }
      drawSkins(); hints();
    };
    return b;
  }));
  hints();
}
const skinInput = name => ({
  up: () => { skinAt = Math.max(0, skinAt - 1); drawSkins(); }, down: () => { skinAt = Math.min(skins.length - 1, skinAt + 1); drawSkins(); },
  a: () => $("#skin-list").children[skinAt].click(), b: closeSkins, x: closeSkins,
})[name]?.();
function closeSkins() { $("#skins").hidden = true; hints(); }

// ---- Sheets: settings, covers, logs, adding games. The program sends the rows, see core/src/sheet.rs.
let sheet = null; // { name, id, data, at, over, browse, ask, edit }: over is the sheet to go back to
const sheetArgs = more => ({ sheet: sheet.name, ...(sheet.id && { id: sheet.id }), ...more });
async function openSheet(name, id, over) {
  $("#notice").hidden = true;
  if (name === "covers") say("Searching");
  try {
    const data = await api("sheet", { sheet: name, ...(id && { id }) });
    sheet = { name, id, data, at: 0, over: over ?? null };
    $("#sheet").hidden = false;
    $("#sheet-note").words = "";
    document.body.classList.add("menu");
    drawSheet();
  } catch (e) { say(e.message); }
}
// Menus that change by themselves, such as the list of Wi-Fi networks. The chosen row stays chosen.
setInterval(async () => {
  const s = sheet;
  if (!s || !s.data.live || s.edit || s.ask !== undefined || s.browse || s.working || testing || keysOpen() || document.body.classList.contains("asleep")) return;
  const now = await api("sheet", sheetArgs()).catch(() => null);
  if (!now || sheet !== s || s.edit || s.ask !== undefined || s.working || JSON.stringify(now) === JSON.stringify(s.data)) return;
  const row = s.data.rows[s.at], of = r => r?.key?.replace(/^(on|off|pair):/, ""), i = now.rows.findIndex(r => r.key && of(r) === of(row)), top = $("#sheet-rows").scrollTop;
  const same = JSON.stringify(s.data.lines) === JSON.stringify(now.lines);
  s.data = now;
  if (i >= 0) s.at = i;
  const note = $("#sheet-note").textContent;
  drawSheet();
  $("#sheet-rows").scrollTop = top;
  // "Searching" is over when what is shown changes.
  $("#sheet-note").textContent = same ? note : "";
}, 2000);
function closeSheet() {
  if (sheet.edit || sheet.ask !== undefined) { sheet.edit = false; sheet.ask = undefined; return drawSheet(); }
  if (sheet.browse) { sheet.browse = null; sheet.at = sheet.from; return drawSheet(); }
  if (sheet.over) { sheet = sheet.over; return refresh(); }
  const running = sheet.name === "running";
  sheet = null;
  $("#sheet").hidden = true;
  if (!open && !playing) document.body.classList.remove("menu");
  if (running && open) openDisc(open); // its questions may be answered by now
  hints();
}
function leaveSheet(then) { sheet = null; $("#sheet").hidden = true; then(); }
const refresh = () => api("sheet", sheetArgs()).then(d => { sheet.data = d; drawSheet(); }).catch(e => say(e.message));
// A message where the player is looking.
let noticeTimer = 0;
function say(text) {
  if (sheet) $("#sheet-note").words = text;
  else if (open) $("#status").words = text;
  else {
    const n = $("#notice");
    n.words = text; n.hidden = false;
    clearTimeout(noticeTimer); noticeTimer = setTimeout(() => { n.hidden = true; }, 9000);
  }
}
const sheetRows = () => sheet.browse ? [
  ...(sheet.browse.mode === "dir" ? [{ kind: "use", label: "Use this folder" }] : []),
  ...(sheet.browse.parent ? [{ kind: "dir", label: "Up one folder", path: sheet.browse.parent }] : []),
  { kind: "dir", label: "Home folder", path: sheet.browse.home },
  ...sheet.browse.list.slice(0, 1500).map(f => ({ kind: f.dir ? "dir" : "pick", label: f.name, own: true, path: f.path }))] : sheet.data.rows;

function drawSheet() {
  const s = sheet, rows = sheetRows(), g = games.find(g => g.id === s.id);
  s.at = Math.min(Math.max(s.at, 0), Math.max(rows.length - 1, 0));
  $("#sheet h2").words = s.browse ? "Choose" : s.data.title;
  $("#sheet-game").textContent = s.browse ? s.browse.dir : g ? g.title : "";
  $("#sheet-lines").replaceChildren(...(s.browse ? [] : s.data.lines).map(t => el("li", "", t)));
  const log = $("#sheet-log");
  log.hidden = !s.data.log || !!s.browse;
  if (s.data.log) { log.textContent = s.data.log.join("\n"); log.scrollTop = log.scrollHeight; }
  $("#sheet-rows").hidden = !log.hidden;
  $("#sheet-rows").classList.toggle("covers", !s.browse && s.name === "covers");
  if (rows[s.at]?.kind === "head") s.at++;
  $("#sheet-rows").replaceChildren(...rows.map((r, i) => {
    if (r.kind === "head") return el("h3", "head", r.label, r.own);
    const b = el("button", `line ${r.kind}`);
    if (r.kind === "cover") {
      const p = el("img");
      p.alt = ""; p.src = `api/picture?${new URLSearchParams({ url: r.value })}`;
      p.onerror = () => { p.remove(); b.classList.add("none"); };
      b.append(p, el("strong", "", r.label, true), el("small", "", r.sub, true));
    } else b.append(el("span", "", r.own ? r.label : s.ask === i ? `${r.label}? Press again to do it` : r.label, r.own));
    if (/^(action|player)$/.test(r.kind) && r.shown) b.append(el("b", "", r.shown));
    if (r.mouse) b.append(seatButtons(r.options, r.value, v => { s.at = i; change(r.key, v); }));
    else if (r.kind === "choice") b.append(el("b", "", (r.options.find(o => o[0] === r.value) || r.options[0])[1]));
    if (r.kind === "file") b.append(el("b", "", r.value || "Choose", !!r.value));
    if (r.kind === "text") {
      if (s.edit && s.at === i) {
        const input = el("input");
        input.value = r.value;
        input.autocomplete = "off"; input.spellcheck = false;
        b.append(input);
        requestAnimationFrame(() => input.focus());
      } else b.append(el("b", "", r.shown || r.value || "None", !!r.value));
    }
    b.onclick = () => { if (s.edit) return; if (s.at !== i) s.ask = undefined; s.at = i; markSheet(); runRow(1); };
    b.onmouseenter = () => { if (!s.edit && s.ask === undefined) { s.at = i; markSheet(false); } };
    return b;
  }));
  markSheet(); hints();
  drawBoard();
}
function markSheet(scroll = true) {
  [...$("#sheet-rows").children].forEach((b, i) => {
    b.classList.toggle("on", i === sheet.at);
    if (i === sheet.at && scroll) {
      if (sheetRows()[i - 1]?.kind === "head") b.previousSibling.scrollIntoView({ block: "nearest" });
      b.scrollIntoView({ block: "nearest" });
    }
  });
  const row = sheetRows()[sheet.at];
  $("#sheet-help")[row?.own ? "textContent" : "words"] = row?.help || "";
}
let failedChange = false;
async function change(key, value) {
  const s = sheet;
  s.working = true; failedChange = false;
  try { await change_(key, value); } finally { s.working = false; }
}
async function change_(key, value) {
  if (sheet.name === "running") return runningRow(key);
  say(key === "repair" ? "Waking the Bluetooth adapter up. This takes up to half a minute" : /^(pair|on|join|hidden):/.test(key) ? "Connecting. This can take a moment" : key === "search" ? "Searching" : key === "found" ? "Fetching the cover" : "Working");
  try {
    const r = await api("set", sheetArgs({ key, value }));
    if (r.added !== undefined) return added(r.added);
    if (key === "found") { // back to the cover's own menu
      sheet = sheet.over || sheet;
      sheet.data = r.sheet; sheet.name = "cover";
      drawSheet(); say(r.note); sound("ready");
      return reload();
    }
    if (key === "remove") { const rest = every.filter(g => g.id !== sheet.id); sheet.over = null; closeSheet(); closeDisc(); return korogameLoad(rest); }
    if (r.id && !r.name) sheet.id = r.id;
    if (r.name) { sheet = { name: r.name, id: r.id, data: r.sheet, at: 0, over: sheet }; sheet.over.browse = null; } else sheet.data = r.sheet;
    drawSheet();
    say(r.note);
    if (sheet.name === "sounds" || sheet.name === "language") { ui = { ...ui, ...await api("ui") }; speak(ui.lang); drawSheet(); say(r.note); drawHome(); }
    if (sheet.name === "platforms") { ui = { ...ui, ...await api("ui") }; show(every); }
    if (sheet.name.startsWith("import-")) { cores = await api("cores"); drawHome(); api("scan").then(korogameLoad).catch(() => {}); }
    if (sheet.name === "cover" || key === "works" || key === "recommended") reload();
  } catch (e) { failedChange = true; drawSheet(); say(e.message); }
}
// The library again, with an open game menu kept up to date.
async function reload() {
  korogameLoad(await api("games"));
  const g = open && games.find(g => g.id === open.id);
  if (g) { const i = menuAt; openDisc(g); menuAt = i; mark(); }
}
async function added(id) {
  sheet.browse = null;
  say("Reading the game");
  await api("scan").then(korogameLoad);
  const g = games.find(g => g.id === id);
  sheet = null; $("#sheet").hidden = true;
  if (g) { openDisc(g); openSheet("cover", id); } else { closeDisc(); say("Added: the games are in the library"); }
}
async function browse(dir) {
  const row = sheet.browse ? sheet.row : sheet.data.rows[sheet.at];
  const list = await api("browse", { mode: row.mode, dir }).catch(e => say(e.message));
  if (!list) return;
  if (!sheet.browse) { sheet.from = sheet.at; sheet.row = row; }
  sheet.browse = { ...list, mode: row.mode };
  sheet.at = 0;
  drawSheet();
}
function pick(path) {
  const key = sheet.row.key;
  sheet.browse = null; sheet.at = sheet.from;
  change(key, path);
}
function runRow(d) {
  const r = sheetRows()[sheet.at];
  if (!r) return;
  if (r.kind === "use") pick(sheet.browse.dir);
  else if (r.kind === "dir") browse(r.path);
  else if (r.kind === "pick") pick(r.path);
  else if (r.kind === "cover") change(r.key, r.value);
  else if (r.kind === "file") browse(r.from);
  else if (r.kind === "player") leaveSheet(showPlayer);
  else if (r.kind === "open" && /^music/.test(r.sheet)) openSheet(r.sheet, r.id, sheet);
  else if (r.kind === "open") openSheet(r.sheet, NAMES[r.sheet] || /^(import-|pads|vibration|bluetooth|wifi|sounds|language|platforms|steam)/.test(r.sheet) ? undefined : sheet.id, sheet);
  else if (r.kind === "tester") openTester();
  else if (r.kind === "keys") openKeys();
  else if (r.mouse) say("Player numbers are chosen with the mouse");
  else if (r.kind === "text") { sheet.edit = true; keyAt = 13; drawSheet(); }
  else if (r.kind === "choice") {
    const i = r.options.findIndex(o => o[0] === r.value);
    change(r.key, r.options[(i + d + r.options.length) % r.options.length][0]);
  } else if (r.confirm && sheet.ask !== sheet.at) { sheet.ask = sheet.at; drawSheet(); }
  else { sheet.ask = undefined; change(r.key, r.value ?? "").then(() => r.player && !failedChange && leaveSheet(showPlayer)); }
}
const page = d => { const log = $("#sheet-log"); if (!log.hidden) log.scrollTop += d * innerHeight / 12; else { sheet.at += d; sheet.ask = undefined; const rows = sheetRows(), free = i => rows[i] && rows[i].kind !== "head"; sheet.at = Math.min(Math.max(sheet.at, 0), rows.length - 1); const by = Math.sign(d) || 1; while (rows[sheet.at] && !free(sheet.at)) sheet.at += by; if (!free(sheet.at)) sheet.at = rows.findIndex((r, i) => free(i)); markSheet(); } };
// Covers stand in rows; the name to search for is above them.
const across = () => $("#sheet-rows").classList.contains("covers") ? getComputedStyle($("#sheet-rows")).gridTemplateColumns.split(" ").length : 0;
function gridMove(x, y) {
  const n = across(), i = sheet.at;
  page(x ? (i ? x : 0) : y > 0 ? (i ? n : 1) : i > n ? -n : -i);
}
const sheetInput = name => across() && { left: 1, right: 1, up: 1, down: 1 }[name] ? gridMove({ left: -1, right: 1 }[name] || 0, { up: -1, down: 1 }[name] || 0) : ({
  up: () => page(-1), down: () => page(1), lb: () => page(-8), rb: () => page(8),
  left: () => sheetRows()[sheet.at]?.kind === "choice" && runRow(-1), right: () => sheetRows()[sheet.at]?.kind === "choice" && runRow(1),
  a: () => runRow(1), b: closeSheet,
})[name]?.();
function endEdit(save) {
  const row = sheet.data.rows[sheet.at], value = $("#sheet-rows input").value;
  sheet.edit = false;
  if (save) change(row.key, value); else drawSheet();
}
// ---- Writing with a controller. A real keyboard works at the same time.
const ROWS = ["1234567890-_", "qwertyuiop@.", "asdfghjklñ:/", "zxcvbnm,!?#&", "áéíóúü'\"$%+=", "*~^()[]{};\\§", "|<>¿¡`°€£·ç "];
let keyAt = 13, capitals = false;
const typing = () => !!(sheet && sheet.edit);
const letters = () => ROWS.join("").split("").map(c => capitals ? c.toUpperCase() : c);
function drawBoard() {
  const b = $("#board");
  b.hidden = !typing();
  if (b.hidden) return;
  b.replaceChildren(...[...letters(), "ABC", "Delete", "Done"].map((c, i) => {
    const k = el("button", (c.length > 1 ? "wide " : "") + (i === keyAt ? "on" : ""), c === " " ? "Space" : c);
    k.tabIndex = -1;
    k.onmousedown = e => e.preventDefault(); // the field keeps the keyboard
    k.onclick = () => { keyAt = i; press(); };
    return k;
  }));
}
function type(change) {
  const i = $("#sheet-rows input");
  if (!i) return;
  i.value = change(i.value);
  i.setSelectionRange?.(i.value.length, i.value.length);
}
function press() {
  const n = letters().length, all = letters();
  if (keyAt < n) type(v => v + all[keyAt]);
  else if (keyAt === n) capitals = !capitals;
  else if (keyAt === n + 1) type(v => [...v].slice(0, -1).join(""));
  else return endEdit(true);
  drawBoard();
}
function boardInput(name) {
  const n = letters().length, W = 12, row = Math.floor(keyAt / W), last = Math.ceil(n / W);
  const go = i => { keyAt = i; drawBoard(); };
  ({
    left: () => go(keyAt >= n ? Math.max(n, keyAt - 1) : keyAt % W ? keyAt - 1 : Math.min(keyAt + W - 1, n - 1)),
    right: () => go(keyAt >= n ? Math.min(n + 2, keyAt + 1) : (keyAt + 1) % W && keyAt + 1 < n ? keyAt + 1 : row * W),
    up: () => go(keyAt >= n ? Math.min(n - 1, (last - 1) * W + (keyAt - n) * 4 + 1) : keyAt >= W ? keyAt - W : n + Math.floor(keyAt / 4)),
    down: () => go(keyAt >= n ? (keyAt - n) * 4 + 1 : keyAt + W < n ? keyAt + W : row < last - 1 ? n - 1 : n + Math.floor((keyAt % W) / 4)),
    a: press, x: () => type(v => [...v].slice(0, -1).join("")), y: () => type(v => v + " "),
    lb: () => { capitals = !capitals; drawBoard(); }, rb: () => { capitals = !capitals; drawBoard(); },
    start: () => endEdit(true), b: closeSheet,
  })[name]?.();
}

// ---- Music: Kororythm's engine plays, its picture is Windows Media Player's. See app/src/music.rs.
let music = null, playing = false, painter = null, visual = "", calm = 0, artOf = "", asking = false;
const time = ms => { const s = Math.max(0, Math.floor(ms / 1000)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`; };
const tune = (what, more) => api("music", { do: what, ...more }).then(m => { if (what !== "art" && what !== "levels") { music = m; drawMusic(); } return m; });
function nowPlaying() {
  const n = el("span", "now");
  if (music?.playing && music.song && !playing) n.append(el("b", "", "♪"), el("i", "", music.song.title, true));
  return n;
}
async function showPlayer() {
  playing = true;
  $("#player").hidden = false;
  document.body.classList.add("menu");
  stir(); hints();
  await tune("state").catch(() => {});
  if (!music?.song && !sheet) openSheet("music");
  try {
    if (!painter) {
      const { batteryEngine, PRESETS } = await import("./visuals/battery.js");
      painter = Object.assign(batteryEngine($("#visual")), { all: PRESETS });
      nextVisual(ui.visual);
    }
    frame();
  } catch (e) { console.log(`visuals: ${e.message}`); painter = null; }
}
function closePlayer() {
  if (!playing) return;
  playing = false;
  $("#player").hidden = true;
  if (!open && !sheet) document.body.classList.remove("menu");
  hints();
  if (screen === "home") drawHome();
}
function nextVisual(name) {
  if (!painter) return;
  const i = painter.all.findIndex(p => p.name === (name || visual));
  const p = painter.all[name ? Math.max(i, 0) : (i + 1) % painter.all.length];
  visual = p.name;
  painter.load(p);
  $("#visual-name").textContent = visual;
  if (!name) api("ui", { visual });
}
// Thirty pictures a second, as Windows Media Player did; never a second question before the first answer.
let due = 0, painting = false;
async function frame() {
  if (painting) return;
  painting = true;
  const c = $("#visual");
  while (playing && painter) {
    const h = Math.min(innerHeight, 720), w = Math.round(h * innerWidth / innerHeight);
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
    if (!document.body.classList.contains("asleep")) {
      const l = await tune("levels").catch(() => null);
      painter.step(l ? Uint8Array.from(atob(l), c => c.charCodeAt(0)) : null);
      painter.present();
    }
    due = Math.max(due + 33, performance.now());
    await new Promise(r => setTimeout(r, Math.max(0, due - performance.now())));
  }
  painting = false;
}
function stir() {
  calm = Date.now();
  document.body.classList.remove("calm");
}
function drawMusic() {
  if (guideIn()) xbox?.update();
  if (!playing) { const n = $("#hints .now"); if (n) n.replaceWith(nowPlaying()); return; }
  const m = music || {}, s = m.song;
  $("#now h2").textContent = m.loading || (s ? s.title : t("No music yet"));
  $("#now p").textContent = m.loading ? t("Opening") : s ? [s.artist, s.album].filter(Boolean).join("  ·  ") : t("Y opens the list of your music and YouTube");
  $("#now-note").words = m.message || "";
  $("#now-bar i").style.width = m.ms ? `${Math.min(100, 100 * m.at / m.ms)}%` : "0";
  $("#now-time").textContent = s ? `${time(m.at)} / ${time(m.ms)}` : "";
  $("#now-volume").style.width = `${(m.volume ?? .8) * 100}%`;
  if (Date.now() - calm > 6000 && m.playing && !sheet && !m.message && !m.loading) document.body.classList.add("calm");
  if ((s?.id || "") !== artOf) {
    artOf = s?.id || "";
    const i = $("#now img"), of = artOf;
    i.hidden = true;
    if (s?.art) tune("art", { text: s.id }).then(a => { if (artOf === of && a) { i.src = a; i.hidden = false; } }).catch(() => {});
  }
  const word = m.playing ? "Pause" : "Resume";
  if ($("#hints").dataset.word !== word) { $("#hints").dataset.word = word; hints(); }
}
setInterval(async () => {
  if (!ui.music || asking || document.body.classList.contains("asleep")) return;
  asking = true;
  const song = music?.song?.id;
  await tune("state").catch(() => {});
  asking = false;
  if (music?.song?.id !== song) { stir(); if (screen === "home" && !playing && !open && !sheet) hints(); }
}, 1000);
function playerInput(name) {
  const quiet = document.body.classList.contains("calm");
  stir();
  const volume = d => tune("volume", { number: Math.min(1, Math.max(0.001, (music?.volume ?? .8) + d)) });
  ({
    a: () => music?.song ? tune("toggle") : openSheet("music"), lb: () => tune("prev"), rb: () => tune("next"),
    left: () => tune("seek", { number: -10 }), right: () => tune("seek", { number: 10 }), up: () => volume(.05), down: () => volume(-.05),
    x: () => nextVisual(), y: () => openSheet("music"), start: () => openSheet("music"), b: () => quiet || closePlayer(),
  })[name]?.();
}
$("#player").onmousemove = stir;

// ---- Players: their numbers at the bottom light up when they press something.
let players = [];
const lights = {};
function drawPlayers() {
  $("#hints .players")?.replaceChildren(...players.map(p => {
    const c = el("span", `player p${p.player}${lights[p.player] > Date.now() ? " lit" : ""}`);
    c.title = p.name; c.append(kit.icon("pad"), el("strong", "", String(p.player)));
    return c;
  }));
}
function lit(n) {
  lights[n] = Date.now() + 350;
  if (!players.some(p => p.player === n)) lookPads();
  drawPlayers();
  setTimeout(drawPlayers, 380);
}
async function lookPads() {
  if (window.KOROGAME_DEMO) return;
  const { pads, keyboard } = await api("pads").catch(() => ({ pads: players }));
  desk = keyboard || desk;
  const names = l => l.map(p => p.player + p.name).join();
  if (names(pads) === names(players)) return;
  const before = players;
  players = pads;
  drawPlayers();
  if (before !== null && looked) for (const p of pads) if (!before.some(b => b.player === p.player && b.name === p.name)) say(`${p.name} is player ${p.player}`);
  looked = true;
}
let looked = false;
setInterval(() => document.body.classList.contains("asleep") || testing || lookPads(), 2500);

// ---- The test: every controller as a picture, moving with what is pressed.
let testing = 0, holding = 0;
// name, x, y, width, height, colour while it is not pressed: in a field of 300 x 200
const PAD = [["lb", 52, 24, 52, 11], ["rb", 196, 24, 52, 11], ["back", 122, 72, 12, 12], ["guide", 138, 48, 24, 24], ["start", 166, 72, 12, 12],
  ["y", 217, 53, 18, 18, "#d99a00"], ["x", 199, 71, 18, 18, "#1f62b8"], ["b", 235, 71, 18, 18, "#c8322b"], ["a", 217, 89, 18, 18, "#3d9b1f"],
  ["up", 104, 108, 14, 14], ["down", 104, 136, 14, 14], ["left", 90, 122, 14, 14], ["right", 118, 122, 14, 14]];
function openTester() {
  $("#tester").hidden = false;
  holding = 0;
  const run = async () => {
    const { pads } = await api("pads").catch(() => ({ pads: [] }));
    if (!testing) return;
    drawTester(pads);
    // Held for a second: a short press is part of the test.
    if (pads.some(p => p.pressed.includes("b"))) { holding ||= Date.now(); if (Date.now() - holding > 1000) return closeTester(); } else holding = 0;
    testing = setTimeout(run, 50);
  };
  testing = setTimeout(run, 0);
  hints();
}
function closeTester() {
  clearTimeout(testing);
  testing = 0;
  $("#tester").hidden = true;
  hints();
}
// Made once for each controller; afterwards only colours and places change.
function testerCard(p) {
  const card = el("article"), field = el("div", "field"), part = {};
  const add = (n, x, y, w, h, color) => {
    const e = part[n] = el("i", "", /^[abxy]$/.test(n) ? n.toUpperCase() : "");
    Object.assign(e.style, { left: `${x / 3}%`, top: `${y / 2}%`, width: `${w / 3}%`, height: `${h / 2}%`, borderRadius: /^(up|down|left|right|lt|rt)$/.test(n) ? "10%" : "99em", background: color || "" });
    field.append(e);
    return e;
  };
  add("body", 14, 38, 272, 118, "#2c3438").style.borderRadius = "24% / 50%";
  add("lt", 52, 4, 52, 12); add("rt", 196, 4, 52, 12);
  part.lt.append(el("u")); part.rt.append(el("u"));
  add("left-well", 56, 60, 40, 40, "#14181a"); add("right-well", 168, 108, 40, 40, "#14181a");
  add("ls", 64, 68, 24, 24); add("rs", 176, 116, 24, 24);
  PAD.forEach(b => add(...b));
  card.append(el("h2", "", `Player ${p.player}`), el("p", "", p.name), field);
  card.pieces = part; // "part" is taken in web pages
  return card;
}
function drawTester(pads) {
  const t = $("#tester"), who = pads.map(p => p.player + p.name).join();
  if (t.who !== who || !t.children.length) {
    t.who = who;
    t.replaceChildren(...pads.length ? pads.slice(0, 4).map(testerCard) : [el("h2", "", "No controller is connected"), el("p", "", "Switch one on, or press Escape")]);
  }
  pads.slice(0, 4).forEach((p, i) => {
    const part = t.children[i].pieces, [lx, ly, lt, rx, ry, rt, hx, hy] = p.axes;
    const on = { up: hy < 0, down: hy > 0, left: hx < 0, right: hx > 0 };
    for (const [n] of [...PAD, ["ls"], ["rs"]]) part[n].classList.toggle("on", !!on[n] || p.pressed.includes(n));
    const move = (n, x, y, h, v) => { part[n].style.left = `${(x + h / 32768 * 9) / 3}%`; part[n].style.top = `${(y + v / 32768 * 9) / 2}%`; };
    move("ls", 64, 68, lx, ly); move("rs", 176, 116, rx, ry);
    part.lt.firstChild.style.width = `${lt / 2.55}%`; part.rt.firstChild.style.width = `${rt / 2.55}%`;
  });
}

// Called by the program when a Windows game ended.
window.korogamePc = r => {
  const g = games.find(g => g.id === r.id);
  if (guiding?.g?.id === r.id && quitting !== r.id) closeDisc();
  if (waits.some(p => p.id === r.id)) { waits = waits.filter(p => p.id !== r.id); if (open === g) openDisc(g); drawHome(); }
  else if (g && open === g && !busy) openDisc(g); // no longer "Go to the game"
  if (quitting === r.id) { quitting = ""; return; } // the player ended it
  if (!g || (r.seconds > 90 && !r.text.length)) return;
  const what = r.seconds > 90 ? "" : `${g.title} ended after ${r.seconds} seconds. `;
  if (what || r.text.length) say(`${what}${r.text.length ? r.text.join(". ") : "The log shows no known problem"}. More in Proton settings`);
};

const tick = () => { 
  const now = new Date().toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit" });
  document.querySelectorAll(".clock").forEach(c => { c.textContent = now; });
};
setInterval(tick, 5000);
let drawn = "";
window.korogameLoad = list => { every = list; show(list); };
function show(list) {
  list = list.filter(g => visible().includes(g.platform));
  const now = JSON.stringify([list, ui.hidden]);
  if (now === drawn) return; // nothing new: do not play the entrance again
  drawn = now;
  games = list; titles = new Set(every.map(g => g.title)); rebuild(); drawHome();
}
if (window.KOROGAME_DEMO) $("#boot").hidden = true;
if (!window.KOROGAME_DEMO) Promise.all([api("skins"), api("ui")]).then(([list, saved]) => {
  ui = saved; skins = list; recent = ui.recent;
  speak(ui.lang);
  if (coresOpen()) drawCores();
  if (every.length) show(every); // the games came first: now without the hidden platforms
  lookPads();
  return useSkin(ui.skin || FIRST_SKIN);
});
if (!window.KOROGAME_DEMO) api("cores").then(list => { cores = list; if (!ready()) showCores(); drawHome(); return ready(); }).then(async ok => { ui = { ...await api("ui"), ...ui }; if (ok) boot(); else $("#boot").hidden = true; }).catch(() => { $("#boot").hidden = true; });
if (!window.KOROGAME_DEMO) api("games").then(korogameLoad).catch(() => korogameLoad([]))
  // Then look for new games, covers and years in the background.
  .then(() => api("scan")).then(korogameLoad).catch(e => console.log(e.message));
