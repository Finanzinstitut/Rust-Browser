// Erzeugt crates/core/assets/resources.json (Scriptlets + Redirect-Ressourcen) aus einem uBlock-Origin-Quellbaum.
// Aufruf: node tools/build-resources.mjs <ublock-src-dir> <out.json>
import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [src, out] = process.argv.slice(2);
const load = p => import(pathToFileURL(resolve(join(src, p))).href);
const b64 = data => Buffer.from(data).toString('base64');

const { builtinScriptlets } = await load('src/js/resources/scriptlets.js');
const redirects = (await load('src/js/redirect-resources.js')).default;

const resources = [];
for (const s of builtinScriptlets) {
    const isFn = s.name.endsWith('.fn');
    const entry = {
        name: s.name,
        aliases: s.aliases ?? [],
        kind: { mime: isFn ? 'fn/javascript' : 'application/javascript' },
        content: b64(s.fn.toString()),
        dependencies: s.dependencies ?? [],
    };
    if (s.requiresTrust) entry.permission = 1;
    resources.push(entry);
}
const mimes = { gif: 'image/gif', png: 'image/png', js: 'application/javascript', html: 'text/html', css: 'text/css',
    json: 'application/json', mp3: 'audio/mp3', mp4: 'video/mp4', txt: 'text/plain', xml: 'text/xml' };
const taken = new Set(resources.flatMap(r => [r.name, ...r.aliases]));
for (const [name, d] of redirects) {
    if (name === 'click2load.html') continue;
    const mime = mimes[name.split('.').pop()] ?? 'text/plain';
    const aliases = [].concat(d.alias ?? []).filter(a => !taken.has(a));
    if (taken.has(name)) continue;
    [name, ...aliases].forEach(n => taken.add(n));
    resources.push({ name, aliases, kind: { mime }, content: b64(readFileSync(join(src, 'src/web_accessible_resources', name))) });
}
writeFileSync(out, JSON.stringify(resources));
console.log(`${resources.length} Ressourcen`);
