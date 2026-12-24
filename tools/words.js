// Lists texts of Korogame that ui/es.js does not translate. Run from the project folder: deno run --allow-read tools/words.js
const read = f => Deno.readTextFileSync(f), globals = {};
new Function("window", read("ui/es.js"))(globals);
const list = globals.SPANISH.map(e => e[0]);
const fit = list.filter(e => /\{\d?\}/.test(e)).map(e => new RegExp(`^${e.split(/\{\d?\}/).map(p => p.replace(/[.*+?^$()|[\]\\{}]/g, "\\$&")).join("[^]*?")}$`));
const known = t => list.includes(t) || fit.some(f => f.test(t));
const sentence = t => known(t) || ["  ·  ", ". ", ": "].some(by => t.includes(by) && t.split(by).every(p => known(p) || known(p + ".") || !/[a-z]{3}/i.test(p.replace(/\{[^}]*\}/g, ""))));
// Names, file names and what only programs read.
const skip = t => t.length < 3 || /^[\w./:%{}=*#$@!,;()\[\]<>|&?+\\-]*$/.test(t) && !/^[A-Z][a-z]+$/.test(t) || /korogameL|text\/|^\s|\s$|::|WHERE|\\0|%H|\.(dll|exe|SFO|BIN|ini)\b|AppData|My Games|Program Files|memcards|Renderer\/|Video|Core\/|Recompiler|WINEPREFIX|^\W*\{?\w*\}?\W*$/.test(t);
const files = Deno.args.length ? Deno.args : ["app/src", "core/src"].flatMap(d => [...Deno.readDirSync(d)].map(f => `${d}/${f.name}`));
const missing = new Set();
for (const f of files) {
  const text = read(f).split("#[cfg(test)]")[0].split("\n").filter(l => !/^\s*\/\/|eprintln|writeln|desktop::|env\(/.test(l)).join("\n");
  for (const m of text.matchAll(/(?<!b)"((?:[^"\\\n]|\\.)*)"/g)) {
    const t = m[1].replace(/\\"/g, '"').replace(/\{[^}]*\}/g, "{}");
    if (!skip(t) && !sentence(t)) missing.add(`${f}: ${t}`);
  }
}
for (const f of ["ui/app.js"]) for (const m of read(f).replace(/^\s*\/\/.*$/gm, "").matchAll(/"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g)) {
  const t = (m[1] ?? m[2]).replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, "{}");
  if (/ [a-z]|^[A-Z][a-z]+$/.test(t) && !/^[ .#a-z]|[<>=]|^\W|px|vh/.test(t) && !sentence(t)) missing.add(`${f}: ${t}`);
}
console.log([...missing].join("\n") || "every text has its Spanish");
