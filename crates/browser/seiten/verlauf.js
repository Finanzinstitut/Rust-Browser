const [box, q] = feld('suche', { placeholder: 'Verlauf durchsuchen' }), liste = el('div');
seite.append(el('div', { class: 'kopf' }, el('h1', {}, 'Verlauf'), box, sicher('Alles löschen', async () => { await ruf('history_delete', { since: 0 }); zeigen(); })), liste);
const tag = t => { const d = new Date(t), h = new Date(), g = new Date(h - 864e5), n = x => x.toDateString(); return n(d) === n(h) ? 'Heute' : n(d) === n(g) ? 'Gestern' : d.toLocaleDateString('de', { weekday: 'long', day: 'numeric', month: 'long' }); };
let wieviel = 100;
async function zeigen() {
    const l = await ruf('history', { query: q.value, limit: wieviel });
    liste.replaceChildren();
    if (!l.length) return liste.append(leer('uhr', q.value ? 'Nichts gefunden' : 'Hier erscheinen Seiten, die du besucht hast'));
    let wann = '', karte;
    for (const v of l) {
        const t = tag(v.time ?? v.visited ?? v.last);
        if (t !== wann) { wann = t; karte = el('div', { class: 'karte' }); liste.append(el('h2', {}, t), karte); }
        const z = el('a', { class: 'zeile', href: v.url }, zeichen(ort(v.url)), el('div', { class: 'txt' }, el('div', {}, v.title || v.url), el('small', {}, ort(v.url))), el('small', {}, new Date(v.time ?? v.visited ?? v.last).toLocaleTimeString('de', { hour: '2-digit', minute: '2-digit' })), klein('x', 'Entfernen', async e => { e.preventDefault(); await ruf('history_delete', { url: v.url }); z.remove(); }));
        karte.append(z);
    }
    if (l.length === wieviel) liste.append(el('div', { class: 'enden', style: 'justify-content:center;margin-top:18px' }, knopf('Mehr zeigen', () => { wieviel += 200; return zeigen(); })));
}
q.oninput = zeigen;
zeigen();
