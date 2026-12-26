seite.id = 'start';
const uhr = el('div', { id: 'uhr' }), gruss = el('p', { id: 'gruss' });
const ziele = el('div', { id: 'ziele' }), zahl = el('div', { id: 'zahl' });
seite.append(uhr, gruss, el('div', { id: 'suche', onclick: () => ruf('ui_focus') }, symbol('suche'), 'Suchen oder Adresse eingeben'), ziele, zahl);
const zeit = () => {
    const d = new Date(), h = d.getHours(), t = String(h).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0');
    if (uhr.textContent !== t) uhr.textContent = t;
    gruss.textContent = (h < 5 ? 'Gute Nacht' : h < 11 ? 'Guten Morgen' : h < 18 ? 'Schönen Tag' : 'Guten Abend') + ' · ' + ['Sonntag', 'Montag', 'Dienstag', 'Mittwoch', 'Donnerstag', 'Freitag', 'Samstag'][d.getDay()] + ', ' + d.getDate() + '. ' + ['Januar', 'Februar', 'März', 'April', 'Mai', 'Juni', 'Juli', 'August', 'September', 'Oktober', 'November', 'Dezember'][d.getMonth()];
};
zeit();
setInterval(zeit, 5000);
ruf('top_sites', { limit: 8 }).then(l => ziele.append(...l.map((s, i) => {
    const n = ort(s.url);
    return el('a', { class: 'ziel', href: s.url, title: s.title || n, style: `animation-delay:${80 + i * 35}ms` }, el('div', { class: 'kachel', style: farbe(n) }, n[0].toUpperCase()), el('span', {}, n));
})));
ruf('ui_info').then(i => zahl.append(symbol('schild'), el('b', {}, i.blocked.toLocaleString('de')), 'Anfragen von Werbung und Trackern blockiert'));
