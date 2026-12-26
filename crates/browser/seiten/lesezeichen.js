const [box, q] = feld('suche', { placeholder: 'Lesezeichen durchsuchen' }), liste = el('div');
seite.append(el('div', { class: 'kopf' }, el('h1', {}, 'Lesezeichen'), box), liste);
async function zeigen() {
    const l = await ruf('bookmarks', { query: q.value });
    liste.replaceChildren(l.length ? el('div', { class: 'karte' }, l.map(b => {
        const z = el('a', { class: 'zeile', href: b.url }, zeichen(ort(b.url)), el('div', { class: 'txt' }, el('div', {}, b.title || b.url), el('small', {}, ort(b.url))), klein('x', 'Entfernen', async e => { e.preventDefault(); await ruf('bookmark_toggle', { url: b.url, title: b.title }); z.remove(); }));
        return z;
    })) : leer('buch', q.value ? 'Nichts gefunden' : 'Mit Strg+D speicherst du die Seite, die du gerade ansiehst'));
}
q.oninput = zeigen;
zeigen();
