"use strict";
// Draws the Xbox 360's Guide from the layouts in the player's own system update (core/src/xui.rs makes
// original/guide/guide.json of them): their boxes, colours, pictures, sounds and movements. What the rows do is in app.js.
const guideArt = {}; // pictures by name
class XuiNode {
  // from: the piece of the layout; size: what it has to fill, when that differs from its own size
  constructor(from, up, data, width, height) {
    this.from = from; this.up = up; this.data = data;
    this.own = { ...from.p };
    this.now = { ...this.own };
    this.base = [this.own.Width ?? 60, this.own.Height ?? 30]; // what the children were placed in
    if (width !== undefined) [this.now.Width, this.now.Height] = [width, height];
    this.el = document.createElement("div");
    this.el.className = `xui ${from.c.replace("Xui", "")}`;
    this.kids = (from.k || []).map(k => this.add(new XuiNode(k, this, data)));
    const look = this.now.Visual && data.skin[this.now.Visual];
    if (look) this.look = this.add(new XuiNode(look, this, data, this.now.Width ?? 60, this.now.Height ?? 30));
  }
  add(n) { this.el.append(n.el); return n; }
  find(id) { return this.from.p.Id === id ? this : [...this.kids, this.look].reduce((r, k) => r || k?.find(id), null); }
  child(id) { return this.kids.find(k => k.from.p.Id === id); }
  // The control whose look this belongs to: texts and pictures show what that one holds.
  owner() { let n = this; while (n && n.up?.look !== n) n = n.up; return n?.up; }
  // Where it is now. A piece keeps its distance to the sides it is tied to.
  box() {
    const p = this.now;
    let [x, y] = p.Position || [0, 0], w = p.Width ?? 60, h = p.Height ?? 30;
    if (this.up && this.up.look !== this) {
      const [dw, dh] = this.up.grown(), a = p.Anchor || 0;
      if (a & 4) a & 1 ? w += dw : x += dw;
      if (a & 8) a & 2 ? h += dh : y += dh;
    }
    if (this.up?.look === this) [x, y] = [0, 0];
    return [x, y, w, h];
  }
  size() { const b = this.box(); return [b[2], b[3]]; }
  grown() { const s = this.size(); return this.up?.look === this ? [s[0] - this.base[0], s[1] - this.base[1]] : [0, 0]; }
  draw() {
    if (this.up?.look === this) [this.now.Width, this.now.Height] = this.up.size();
    const p = this.now, s = this.el.style, u = v => `calc(${+(+v).toFixed(3)} * var(--u))`, [x, y, w, h] = this.box();
    s.display = p.Show === false ? "none" : "";
    if (p.Show === false) return;
    s.left = u(x); s.top = u(y); s.width = u(w); s.height = u(h);
    s.opacity = p.Opacity ?? 1;
    const turn = p.Rotation ? 2 * Math.atan2(p.Rotation[2], p.Rotation[3]) : 0, scale = p.Scale || [1, 1];
    s.transform = [Math.abs(Math.sin(turn / 2)) > 1e-4 && `rotate(${turn.toFixed(4)}rad)`, (scale[0] !== 1 || scale[1] !== 1) && `scale(${scale[0]},${scale[1]})`].filter(Boolean).join(" ") || "none";
    s.transformOrigin = p.Pivot ? `${u(p.Pivot[0])} ${u(p.Pivot[1])}` : "0 0";
    if (p.ClipChildren) s.overflow = "hidden";
    const c = this.from.c;
    if (c === "XuiFigure") this.figure(p, s, w);
    else if (c === "XuiNineGrid") this.frame(p, s);
    else if (/^XuiText(Presenter)?$/.test(c)) this.text(p, s, u);
    else if (/^XuiImage(Presenter)?$/.test(c)) this.picture(p, s);
    for (const k of this.kids) k.draw();
    this.look?.draw();
  }
  color(c, by) {
    const n = i => parseInt(c.slice(i, i + 2), 16), f = by ? i => parseInt(by.slice(i, i + 2), 16) / 255 : () => 1;
    return `rgba(${[2, 4, 6].map(i => Math.round(n(i) * f(i))).join(",")},${(n(0) / 255 * f(0)).toFixed(3)})`;
  }
  figure(p, s, w) {
    const f = p.Fill || {}, g = f.Gradient || {}, by = p.ColorFactor, stops = (g.StopColor || []).map((c, i) => `${this.color(c, by)} ${((g.StopPos?.[i] ?? i) * 100).toFixed(1)}%`).join(",");
    if (f.FillType === 0) s.background = "none";
    else if (f.FillType === 2 && stops) s.background = `linear-gradient(${90 + (f.Rotation || 0)}deg,${stops})`;
    // The only round one is the ring of light: a quarter of a ring around the corner of its box.
    else if (f.FillType === 3) s.background = `radial-gradient(circle calc(${(w / 2 / (f.Scale?.[0] || .5)).toFixed(3)} * var(--u)) at 0 0,${stops})`;
    else s.background = this.color(f.FillColor || "ff0000ff", by);
  }
  frame(p, s) {
    const url = guideArt[p.TextureFileName?.split("/").pop()];
    if (!url) return;
    const o = [p.TopOffset, p.RightOffset, p.BottomOffset, p.LeftOffset].map(v => v || 0);
    s.boxSizing = "border-box"; s.borderStyle = "solid"; s.borderColor = "transparent";
    s.borderWidth = o.map(v => `calc(${v} * var(--u))`).join(" ");
    s.borderImage = `url("${url}") ${o.join(" ")} ${p.NoCenter ? "" : "fill"} stretch`;
  }
  text(p, s, u) {
    const own = this.owner(), text = this.from.c === "XuiText" ? p.Text : own?.now[["Text", "Text2", "Text3"][p.DataAssociation || 0]];
    const flags = p.TextStyle ?? 16;
    if (this.shown !== text) this.el.replaceChildren(Object.assign(document.createElement("span"), { textContent: this.shown = text || "" }));
    s.color = this.color(p.TextColor || "ff000000", p.ColorFactor);
    s.fontSize = u((p.PointSize ?? 14) * 4 / 3);
    s.justifyContent = flags & 0x200 ? "flex-end" : flags & 0x400 ? "center" : "flex-start";
    s.alignItems = flags & 0x10 ? "center" : "flex-start";
  }
  picture(p, s) {
    const own = this.owner(), path = this.from.c === "XuiImage" ? p.ImagePath : p.DataAssociation === 1 ? "" : own?.now.ImagePath, name = path?.split("/").pop();
    const url = guideArt[name] && (p.ColorFactor ? tinted(name, p.ColorFactor) : guideArt[name]);
    s.background = url ? `url("${url}") center / contain no-repeat` : "none";
  }
  // ---- movement: sixty steps a second, between two named moments
  at(frame) {
    for (const [id, names, keys] of this.from.t || []) {
      const child = this.child(id);
      if (!child) continue;
      let i = keys.findLastIndex(k => k[0] <= frame);
      if (i < 0) i = 0;
      const a = keys[i], b = keys[i + 1];
      let part = b && a[1] !== 1 ? Math.min(1, Math.max(0, (frame - a[0]) / (b[0] - a[0]))) : 0;
      if (a[1] === 2) part = a[2][0] < 0 && a[2][1] > 0 ? part * part * (3 - 2 * part) : part; // slow at both ends
      names.forEach((n, j) => {
        const v = between(a[3][j], b ? b[3][j] : a[3][j], part, n);
        if (n === "File") { if (a[0] > this.past && a[0] <= frame && a[3][j] && !this.quiet) guideSound(a[3][j]); return; }
        const [top, ...deep] = n.split(".");
        if (!deep.length) child.now[top] = v;
        else { child.now[top] = structuredClone(child.now[top] || {}); let o = child.now[top]; deep.slice(0, -1).forEach(d => { o = o[d] ||= {}; }); o[deep.at(-1)] = v; }
      });
    }
    this.past = frame;
  }
  moment(name) { return (this.from.f || []).find(f => f[0] === name)?.[1]; }
  // Ends when it arrived, or at once when something else starts to move the same piece.
  play(name, { from, jump } = {}) {
    let a = from ?? this.moment(name);
    const b = this.moment(`End${name}`) ?? this.moment(`${name}End`) ?? a;
    if (a === undefined) return Promise.resolve();
    cancelAnimationFrame(this.timer); this.arrived?.();
    if (jump) { this.quiet = true; this.at(b); this.quiet = false; this.draw(); return Promise.resolve(); }
    return new Promise(ok => {
      this.arrived = ok;
      const start = performance.now();
      this.past = a - .01;
      const run = now => {
        const f = Math.min(b, a + (now - start) * .06);
        this.at(f); this.draw();
        if (f < b) this.timer = requestAnimationFrame(run); else { this.arrived = null; ok(); }
      };
      this.at(a); this.draw();
      this.timer = requestAnimationFrame(run);
    });
  }
}
function between(a, b, part, name) {
  if (!part || typeof a !== typeof b) return a;
  if (typeof a === "number") return a + (b - a) * part;
  if (Array.isArray(a)) return a.map((v, i) => v + (b[i] - v) * part);
  if (/Color/.test(name)) return [0, 2, 4, 6].map(i => { const n = s => parseInt(s.slice(i, i + 2), 16); return Math.round(n(a) + (n(b) - n(a)) * part).toString(16).padStart(2, "0"); }).join("");
  return a;
}
const tints = {};
// The console's icons are white: the layout gives them their colour.
function tinted(name, color) {
  const key = name + color;
  if (tints[key]) return tints[key];
  const i = guideArt[`${name}#`];
  if (!i?.naturalWidth) return guideArt[name];
  const c = document.createElement("canvas"), g = c.getContext("2d");
  c.width = i.naturalWidth; c.height = i.naturalHeight;
  g.drawImage(i, 0, 0);
  g.globalCompositeOperation = "source-in";
  g.fillStyle = `#${color.slice(2)}`;
  g.fillRect(0, 0, c.width, c.height);
  return tints[key] = c.toDataURL();
}
let guideSound = () => {};

// tabs: four lists of rows { text, count, run, small }, in the console's order. Everything else is the console's.
class XboxGuide {
  static async load(sound) {
    const r = await fetch("original/guide/guide.json");
    if (!r.ok) return null;
    const data = await r.json();
    await Promise.all(data.pictures.map(n => new Promise(ok => {
      const i = new Image();
      i.onload = i.onerror = ok;
      guideArt[n] = i.src = `original/guide/${n}`;
      guideArt[`${n}#`] = i;
    })));
    guideSound = f => sound(f.split("/").pop().replace(/\.[a-z]+$/, ""));
    return new XboxGuide(data);
  }
  constructor(data) { this.data = data; this.open = false; this.tab = 2; this.rows = {}; this.spot = {}; }
  // `about`: { words: text => text, tabs: () => rows of each tab, music: () => state, player: number, time: text, legend, art }
  show(host, about, tab = 2) {
    this.about = about; this.open = true; this.tab = tab; this.spot = {}; this.moving = false;
    const { data } = this, w = about.words;
    this.back = new XuiNode(data.back.k[0], null, data);
    this.main = new XuiNode(data.main.k[0], null, data);
    this.tabs = this.main.child("Tabscene");
    const stage = document.createElement("div");
    stage.className = "xui-stage";
    stage.append(this.back.el);
    this.back.find("AppHostElementId").el.append(this.main.el);
    host.replaceChildren(stage);
    host.hidden = false;
    const all = n => { if (/^Tab\d$/.test(n.from.p.Id)) return; if (n.from.c === "XuiText" || n.now.Text) n.now.Text = w(n.now.Text || ""); n.kids.forEach(all); };
    all(this.main);
    for (const [k, text] of Object.entries(about.legend)) {
      this.back.find(`${k}Text`).now.Text = w(text);
      this.back.find(`${k}Text`).now.Show = this.back.find(`${k}Button`).now.Show = true;
    }
    this.back.find("YText").now.Width = 160; // the last one, and a longer word than theirs
    this.back.find("DateTimeTextId").now.Text = about.time;
    const ring = this.main.find("ROL");
    ring.now.Show = !!about.player;
    ring.look.kids.forEach(k => { const n = /^light(\d)$/.exec(k.from.p.Id); if (n) k.now.Show = +n[1] === about.player; });
    if (about.art) this.back.find("GamerPic").el.append(about.art);
    this.fill();
    const t = this.tabs, name = `${tab}Close`;
    this.back.play("ClosedToHalf");
    t.quiet = true; t.at(t.moment(name)); t.quiet = false;
    this.main.draw();
    // The panel unfolds, then the blades come out of it.
    this.wait = setTimeout(() => { this.main.play(name); t.play(name); }, 230);
  }
  hide() {
    if (!this.open) return Promise.resolve();
    this.open = false;
    clearTimeout(this.wait);
    return this.back.play("HalfToClosed");
  }
  // The rows of every tab. Keeps the chosen one.
  fill() {
    const tabs = this.about.tabs();
    tabs.forEach((list, i) => {
      const scene = this.tabs.child(`Tab${i + 1}`), n = i + 1;
      scene.kids.forEach(k => k.el.remove());
      scene.kids = [];
      this.rows[n] = list.map((r, y) => {
        const look = r.count === undefined ? "XuiButtonGuide" : "btn_Count";
        const b = scene.add(new XuiNode({ c: "XuiNavButton", p: { Id: `row${y}`, Width: 323, Height: 28, Position: [0, 1 + 28 * y, 0], Visual: look, Text: r.own ? r.text : this.about.words(r.text), Text2: r.count } }, scene, this.data));
        scene.kids.push(b);
        b.run = r.run;
        b.el.onclick = () => { this.pick(y); r.run(); };
        return b;
      });
      if (n === 3 && this.about.music()) this.player(scene);
      this.spot[n] = Math.min(this.spot[n] ?? 0, this.rows[n].length - 1);
    });
    this.mark(true);
    this.tabs.draw();
  }
  // The console's small music player, below the rows of the media tab.
  player(scene) {
    const n = scene.add(new XuiNode(this.data.player.k[0], scene, this.data)), y = this.rows[3].length;
    n.now.Position = [0, 144, 0];
    scene.kids.push(n);
    this.mini = n;
    const get = id => n.find(id), row = get("btnPlaylist"), doing = this.about.controls;
    const buttons = ["btnPlay", "btnPrev", "btnStop", "btnNext", "btnPlaybackMode", "btnVolume"].map(get);
    row.run = doing.list;
    this.rows[3].push(row);
    this.buttons = buttons;
    this.button = 0; this.sliding = false;
    [doing.toggle, doing.prev, doing.stop, doing.next, doing.mode, () => this.slide(true)].forEach((f, i) => {
      buttons[i].run = f;
      buttons[i].el.onclick = () => { this.pick(y + 1); this.button = i; this.mark(); f(); };
    });
    row.el.onclick = () => { this.pick(y); doing.list(); };
    this.rows[3].push(buttons);
    this.slide(false);
    this.update(true);
  }
  slide(on) {
    this.sliding = on;
    this.mini.find("sceneControlsContainer").now.Show = !on;
    this.mini.find("sliderVolume").now.Show = this.mini.find("imgVolume").now.Show = on;
    this.update(true);
  }
  // After the music changed.
  update(force) {
    const m = this.open && this.mini && this.about.music();
    if (!m) return;
    const now = JSON.stringify([m.song?.title, m.song?.artist, m.playing, m.shuffle, m.volume, m.loading, m.message]);
    if (now === this.heard && !force) return;
    this.heard = now;
    this.mini.find("btnPlaylist").now.Text = m.message ? this.about.words(m.message) : m.loading || (m.song ? [m.song.title, m.song.artist].filter(Boolean).join("  ·  ") : this.about.words("No music yet"));
    this.mini.find("btnPlay").now.ImagePath = m.playing ? "mediaPause.png" : "mediaPlay.png";
    this.mini.find("btnPlaybackMode").now.ImagePath = m.shuffle ? "mediaShufflePlayback.png" : "mediaNormalPlayback.png";
    const s = this.mini.find("sliderVolume").look.child("SliderBody"), v = 270 * (m.volume ?? .8);
    s.child("Bar_mid").now.Width = v;
    s.child("Slider").now.Position = [v - 15.9, 17, 0];
    this.mini.draw();
  }
  pick(i) { const old = this.spot[this.tab]; this.spot[this.tab] = i; this.mark(); return old !== i; }
  mark(quiet) {
    for (const n of [1, 2, 3, 4]) this.rows[n].forEach((b, y) => {
      const on = n === this.tab && y === this.spot[n];
      (Array.isArray(b) ? b : [b]).forEach((b, i) => {
        const lit = on && (!Array.isArray(this.rows[n][y]) || i === this.button);
        if (b.lit === lit) return;
        b.look.quiet = true; // the sound comes from the row, once
        b.look.play(lit ? "Focus" : b.lit === undefined ? "Normal" : "KillFocus", { jump: quiet || b.lit === undefined });
        b.look.quiet = true;
        b.lit = lit;
      });
    });
  }
  async turn(by) {
    const to = this.tab + by;
    if (this.moving || to < 1 || to > 4) return false;
    this.moving = true;
    if (this.sliding) this.slide(false);
    const name = `${this.tab}To${to}`;
    this.tab = to;
    this.mark(true);
    await this.tabs.play(name);
    this.moving = false;
    return true;
  }
  // Gives what it did: "move", "select", "back" or nothing.
  input(name) {
    const rows = this.rows[this.tab], at = this.spot[this.tab], here = rows[at], across = Array.isArray(here);
    if (this.sliding) {
      if (name === "left" || name === "right") { this.about.controls.volume(name === "left" ? -.05 : .05); return ""; }
      if (name === "a" || name === "b") { this.slide(false); return "back"; }
    }
    if ((name === "left" || name === "right") && across) {
      const to = this.button + (name === "left" ? -1 : 1);
      if (to >= 0 && to < here.length) { this.button = to; this.mark(); return "move"; }
    }
    if (name === "left" || name === "lb") { this.turn(-1); return ""; }
    if (name === "right" || name === "rb") { this.turn(1); return ""; }
    if (name === "up" || name === "down") return this.pick(Math.min(rows.length - 1, Math.max(0, at + (name === "up" ? -1 : 1)))) ? "move" : "";
    if (name === "a") { (across ? here[this.button] : here)?.run(); return "select"; }
    return "";
  }
}
