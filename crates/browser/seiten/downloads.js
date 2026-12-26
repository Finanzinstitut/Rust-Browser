const liste = el('div');
seite.append(el('h1', {}, 'Downloads'), liste);
const groesse = n => n > 1e9 ? (n / 1e9).toFixed(1).replace('.', ',') + ' GB' : n > 1e6 ? (n / 1e6).toFixed(1).replace('.', ',') + ' MB' : Math.ceil(n / 1e3) + ' KB';
let alt = '';
async function zeigen() {
    const l = await ruf('ui_downloads'), neu = JSON.stringify(l);
    if (neu !== alt) {
        alt = neu;
        liste.replaceChildren(l.length ? el('div', { class: 'karte' }, l.map((d, i) => el('div', { class: 'zeile' }, el('div', { class: 'zeichen schlicht' }, symbol('datei')), el('div', { class: 'txt' }, el('div', {}, d.name), el('small', {}, d.error || (d.ready ? groesse(d.size) : d.size ? `${groesse(d.done)} von ${groesse(d.size)}` : groesse(d.done))), !d.ready && !d.error && el('div', { class: 'balken', style: 'margin-top:7px' }, el('i', { style: `width:${d.size ? d.done / d.size * 100 : 30}%` }))),
            d.ready && knopf('Öffnen', () => ruf('ui_file', { index: i })), d.ready && klein('ordner', 'Im Ordner zeigen', () => ruf('ui_file', { index: i, folder: true }))))) : leer('runter', 'Was du herunterlädst, erscheint hier'));
    }
    setTimeout(zeigen, l.some(d => !d.ready && !d.error) ? 250 : 1200);
}
zeigen();
