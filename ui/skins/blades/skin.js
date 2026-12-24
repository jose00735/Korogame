"use strict";
// All numbers are pixels of a 1920x1080 screen, measured on pictures of the first dashboard.
(() => {
  const vh = n => `${(n / 10.8).toFixed(3)}vh`;
  const PITCH = 69, LEFT = 73, RIGHT = 118, EDGE = 20, WIDE = 190; // blade distance, outer margins, room for shadows
  const COLORS = { home: "#50fa45", pc: "#ffa629", ps1: "#c9ced2", ps2: "#45a8ff", ps3: "#f2d13c", n64: "#ff5a4a", switch: "#ff3b52", system: "#a98dff" };
  const L = y => EDGE + 176 * (y / 1080) * (1 - y / 1080); // the bulge every edge follows
  const line = (off, from, to) => {
    const p = [];
    for (let i = 0; i <= 24; i++) { const y = from + (to - from) * i / 24; p.push(`${(L(y) + off).toFixed(1)} ${y.toFixed(1)}`); }
    return p.join("L");
  };
  const cache = {};
  /* One blade: silver, with a hollow for the name that starts at `top`. color: it is the open one. */
  function picture(top, color) {
    const key = top + (color || "");
    if (cache[key]) return cache[key];
    const R = 57, start = color ? 718 : 703, end = color ? 855 : 813, l = y => L(y);
    // Where silver ends: down the right side, round into the hollow, along it, and back out.
    const contour = !top ? `M${line(R, 0, 1080)}` : `M${line(R, 0, top - 22)}Q${l(top) + R} ${top - 3} ${l(top) + R - 15} ${top - 3}L${l(top) + 30} ${top}Q${l(top) + 13} ${top + 1} ${l(top) + 13} ${top + 20}`
      + `L${line(13, top + 20, start)}C${l(start) + 15} ${start + 38} ${l(end) + R - 2} ${end - 62} ${l(end) + R} ${end}L${line(R, end, 1080)}`;
    const strokes = (from, to, step, shade) => {
      let s = "";
      for (let o = from; step > 0 ? o < to : o > to; o += step) s += `<path d="M${line(o, 0, 1080)}" stroke="#000" stroke-opacity="${shade((o - from) / (to - from)).toFixed(3)}" stroke-width="${Math.abs(step) + .3}" fill="none"/>`;
      return s;
    };
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${WIDE}" height="1080" viewBox="0 0 ${WIDE} 1080"><defs>
      <linearGradient id="s" gradientUnits="userSpaceOnUse" x1="${EDGE}" y1="0" x2="${EDGE + 100}" y2="0"><stop offset="0" stop-color="#e9e9e9"/><stop offset=".45" stop-color="#f3f3f3"/><stop offset="1" stop-color="#dcdcdc"/></linearGradient>
      <linearGradient id="h" x1="0" y1="0" x2="0" y2="1">${color
        ? `<stop offset="0" stop-color="#000" stop-opacity=".25"/><stop offset=".25" stop-color="#000" stop-opacity=".38"/><stop offset=".5" stop-color="#000" stop-opacity=".22"/><stop offset=".8" stop-color="#000" stop-opacity=".35"/><stop offset="1" stop-color="#000" stop-opacity=".55"/>`
        : `<stop offset=".2" stop-color="#c9cbcb"/><stop offset=".42" stop-color="#dadada"/><stop offset=".6" stop-color="#a2a2a2"/><stop offset="1" stop-color="#9a9a9a"/>`}</linearGradient>
      <linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".45"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>
      <linearGradient id="b" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".1"/><stop offset=".5" stop-color="#fff" stop-opacity=".75"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>
      <clipPath id="c"><path d="${contour}L${line(0, 1080, 0)}Z"/></clipPath>
      <clipPath id="i"><path d="M${line(12, 0, 1080)}L${line(67, 1080, 0)}Z"/></clipPath></defs>
      ${strokes(0, -11, -1.5, t => .5 * (1 - t))}
      ${color ? strokes(68, 100, 2, t => (1 - t) ** 1.6) : ""}
      <path d="M${line(0, 0, 1080)}L${line(69, 1080, 0)}Z" fill="${color || "#8b8b8b"}"/>
      <path d="M${line(0, 0, 1080)}L${line(69, 1080, 0)}Z" fill="url(#h)"/>
      ${color ? `<g clip-path="url(#i)"><ellipse cx="${l(top) + 34}" cy="${top + 22}" rx="36" ry="46" fill="url(#g)"/>
        <path d="M${l(start) + 14} ${start - 40}C${l(start) + 44} ${start - 20} ${l(end) + 62} ${start + 40} ${l(end) + 58} ${end - 10}C${l(end) + 40} ${end - 70} ${l(start) + 22} ${start + 50} ${l(start) + 14} ${start}Z" fill="url(#b)"/></g>` : ""}
      ${color ? strokes(60, 69, 1.5, t => .3 * t) : strokes(56, 70, 1.5, t => .1 + .55 * t)}
      <path d="${contour}L${line(0, 1080, 0)}Z" fill="url(#s)"/>
      <g clip-path="url(#c)" fill="none"><path d="M${line(0, 0, 1080)}" stroke="#a4a4a4" stroke-width="7"/><path d="M${line(6, 0, 1080)}" stroke="#d4d4d4" stroke-width="5"/>
        <path d="${contour}" stroke="#fff" stroke-width="9"/></g>
      <path d="${contour}" fill="none" stroke="#606060" stroke-opacity=".85" stroke-width="2"/></svg>`;
    return cache[key] = `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
  }
  const TOPS = [180, 208, 228, 243, 255, 265]; // the further from the open blade, the lower its name
  let last = 0;
  korogame.skin("blades", {
    mount(root, sections, k) {
      sections.forEach((s, i) => {
        const panel = k.el("div", "panel"), list = k.el("div", "list");
        panel.style.setProperty("--c", COLORS[s.id] || "#50fa45");
        const own = k.original("blades-background");
        if (own) panel.style.backgroundImage = `url("${own}")`;
        // A blade carries its panel: both travel the same way.
        const n = sections.length, l = LEFT + i * PITCH, r = RIGHT + (n - 1 - i) * PITCH;
        panel.style.setProperty("--l", vh(l + 56));
        panel.style.setProperty("--r", vh(Math.max(RIGHT, r - PITCH) + 56));
        panel.style.setProperty("--away", `calc(100vw - ${vh(l + r + WIDE - 2 * EDGE)})`);
        const waves = k.el("div", "waves");
        if (!own) waves.append(k.el("i"), k.el("i"), k.el("i"));
        panel.append(waves, k.el("div", "head"), k.el("div", "foot"), k.el("h2", "", s.name));
        if (s.id === "home") {
          const card = k.el("div", "card"), about = k.el("dl");
          for (const [name, value] of k.facts()) about.append(k.el("dt", "", name), k.el("dd", "", value));
          const face = k.el("div", "face");
          face.append(k.icon("pad"));
          card.append(k.el("h3", "", k.player()), face, about);
          panel.append(card);
          list.classList.add("low");
        }
        panel.append(list, k.el("div", "detail"));
        const rows = s.items.filter(it => !it.tray).slice(0, s.id === "home" ? 6 : 10);
        for (const it of rows) list.append(k.item(s, it, "row"));
        for (const it of s.items) if (it.tray) panel.append(k.item(s, it, "tray"));
        const blade = k.el("button", "blade");
        blade.append(k.el("div", "edge"), k.el("span", "", s.name.toLowerCase()));
        blade.onclick = () => k.go(i);
        root.append(panel, blade);
      });
      const end = k.el("div", "blade end right");
      end.append(k.el("div", "edge"));
      end.firstChild.style.backgroundImage = picture(0);
      root.append(end);
    },
    show(root, at, item, k) {
      const blades = root.querySelectorAll("button.blade"), n = blades.length;
      const place = (b, i, left) => {
        b.style.transform = left ? `translateX(${vh(LEFT + i * PITCH - EDGE)})` : `translateX(calc(100vw - ${vh(RIGHT + (n - 1 - i) * PITCH - EDGE + WIDE)}))`;
        b.classList.toggle("right", !left);
      };
      blades.forEach((b, i) => {
        const left = i <= at, open = i === at, top = TOPS[Math.min(5, left ? at - i : i - at + 1)];
        place(b, i, left);
        b.classList.toggle("on", open);
        const e = b.firstChild, color = open ? COLORS[b.dataset.id] || getComputedStyle(b.previousSibling).getPropertyValue("--c").trim() : "";
        e.style.backgroundImage = picture(top, color);
        const name = b.lastChild, x = L(top + 100) + (open ? 42 : 40);
        name.style.top = vh(top + 28);
        name.style.left = vh(left ? x : WIDE - x);
      });
      const end = root.querySelector(".end");
      place(end, n - 1, false);
      end.style.visibility = at === n - 1 ? "" : "hidden";
      const from = LEFT + at * PITCH + 56, to = RIGHT + Math.max(0, n - 2 - at) * PITCH + 56;
      document.body.style.setProperty("--from", vh(from));
      document.body.style.setProperty("--to", vh(to));
      root.querySelectorAll(".panel").forEach((p, i) => {
        if (i === at && !p.classList.contains("on")) p.style.setProperty("--turn", i > last ? "9vh" : "-9vh");
        p.classList.toggle("on", i === at);
        p.classList.toggle("under", i < at);
        if (i !== at || !item) return;
        const text = k.el("div");
        text.append(k.el("h3", "", item.game ? item.game.title : item.text), k.el("p", "", item.tray && item.game ? "Last played" : item.sub));
        const d = p.querySelector(".detail");
        if (d.item === item.id) return;
        d.item = item.id;
        d.classList.remove("new"); d.offsetWidth; d.classList.add("new");
        d.replaceChildren(item.game ? k.box(item.game) : k.icon(item.icon), text);
      });
      last = at;
    },
  });
})();
