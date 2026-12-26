'use strict';
// Fremde Daten (Titel, Adressen …) kommen immer nur als Text auf die Seite, nie als HTML.
const ruf = (m, a = {}) => window.oxide.call(m, a);
const seite = document.getElementById('seite');
const el = (tag, eig = {}, ...kinder) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(eig)) {
        if (v === undefined || v === null || v === false) continue;
        if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
        else if (k === 'class') e.className = v;
        else if (k === 'style') e.style.cssText = v;
        else if (k in e && k !== 'list') e[k] = v;
        else e.setAttribute(k, v);
    }
    e.append(...kinder.flat().filter(k => k !== null && k !== undefined && k !== false));
    return e;
};
const pfade = {
    x: 'M6 6l12 12M18 6L6 18', plus: 'M12 5v14M5 12h14', schild: 'M12 3l7.5 3v5.5c0 4.6-3.1 8-7.5 9.5-4.4-1.5-7.5-4.900-7.500-9.500V6z', suche: 'M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M20 20l-4-4',
    uhr: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M12 7v5l3.500 2', runter: 'M12 4v11M7 11l5 5 5-5M5 20h14', schluessel: 'M8 11a5 5 0 1 1 0 10 5 5 0 0 1 0-10M11.700 12.300L20.500 3.500M16 8l3 3M18.500 5.500l2 2',
    buch: 'M6 4h12v16.500l-6-4-6 4z', korb: 'M5 7h14M10 7V4.500h4V7M7 7l1 13h8l1-13', kopie: 'M9 9h11v11H9zM5 15H4V4h11v1', auge: 'M2.500 12C6 6 18 6 21.500 12 18 18 6 18 2.500 12M12 9.500a2.500 2.500 0 1 1 0 5 2.500 2.500 0 0 1 0-5',
    schloss: 'M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3', stift: 'M4 20h4L19 9l-4-4L4 16z', datei: 'M7 3h7l5 5v13H7zM14 3v5h5', ordner: 'M3 6h6l2 2h10v11H3z', wuerfel: 'M5 5h14v14H5zM9 9h.01M15 15h.01M12 12h.01M15 9h.01M9 15h.01', rein: 'M12 3v10M8 9.500l4 4 4-4M4 14v4.500A2.500 2.500 0 0 0 6.500 21h11a2.500 2.500 0 0 0 2.500-2.500V14',
};
const symbol = n => {
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('class', 'sy'); p.setAttribute('d', pfade[n]); s.append(p);
    return s;
};
const ort = u => { try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return String(u); } };
const farben = [['#ff8a5c', '#e64f8a'], ['#a55bff', '#625cff'], ['#40beaa', '#2882dc'], ['#ffb450', '#ff6e5a'], ['#6e96ff', '#965af0']];
const farbe = n => { let h = 7; for (const c of new TextEncoder().encode(n)) h = (Math.imul(h, 31) + c) >>> 0; const f = farben[h % 5]; return `background:linear-gradient(135deg,${f[0]},${f[1]})`; };
const zeichen = n => el('div', { class: 'zeichen', style: farbe(n) }, (n[0] ?? '?').toUpperCase());
const fehler = e => ruf('ui_toast', { text: e.message ?? String(e) });
const versuch = f => async e => { try { await f(e); } catch (x) { fehler(x); } };
const knopf = (text, f, art = '') => el('button', { class: 'knopf ' + art, onclick: versuch(f) }, text);
const klein = (sym, titel, f) => el('button', { class: 'klein', title: titel, onclick: versuch(e => { e.stopPropagation(); return f(e); }) }, symbol(sym));
const leer = (sym, text) => el('div', { class: 'leer' }, symbol(sym), text);
const feld = (sym, eig) => { const i = el('input', eig); return [el('label', { class: 'feld' }, sym && symbol(sym), i), i]; };
// Zweimal klicken, bevor etwas endgültig weg ist
const sicher = (text, f) => { const b = el('button', { class: 'knopf boese' }, text); let da = false; b.onclick = versuch(async () => { if (!da) { da = true; b.textContent = 'Wirklich?'; setTimeout(() => { da = false; b.textContent = text; }, 3000); return; } da = false; b.textContent = text; await f(); }); return b; };
