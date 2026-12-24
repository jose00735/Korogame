"use strict";
korogame.skin("metro", {
  mount(root, sections, k) {
    const tabs = k.el("nav", "tabs"), track = k.el("div", "track"), who = k.el("div", "who"), name = k.el("div"), face = k.el("div", "face");
    const own = k.original("metro-background");
    root.style.background = own ? `center/cover url("${own}")` : "";
    name.append(k.el("strong", "", k.player()), k.el("time", "clock"));
    face.append(k.icon("pad"));
    who.append(name, face);
    sections.forEach((s, i) => {
      const tab = k.el("button", "", s.name.toLowerCase());
      tab.onclick = () => k.go(i);
      tabs.append(tab);
      const page = k.el("div", "page");
      let games = 0;
      for (const it of s.items) page.append(k.item(s, it, it.game && !it.tray ? `tile picture p${games++}` : "tile"));
      track.append(page);
    });
    root.append(who, tabs, track);
  },
  show(root, at) {
    const tabs = root.querySelector(".tabs"), all = [...tabs.children], on = all[at];
    all.forEach((b, i) => b.classList.toggle("on", i === at));
    // More names than fit: they move until the open one and the next are on the screen.
    const next = all[Math.min(at + 1, all.length - 1)], room = innerWidth * .97 - tabs.offsetLeft;
    tabs.style.transform = `translateX(${-Math.max(0, Math.min(on.offsetLeft, next.offsetLeft + next.offsetWidth - room))}px)`;
    root.querySelectorAll(".page").forEach((p, i) => {
      p.classList.toggle("on", i === at);
      // Pages at the side are a little smaller, and only their edge is visible.
      p.style.transform = `translateX(${((i - at) * 1428 / 10.8).toFixed(3)}vh) scale(${i === at ? 1 : 0.936})`;
    });
  },
});
