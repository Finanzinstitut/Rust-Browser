(async () => {
    const [info, suche, filter] = await Promise.all([ruf('ui_info'), ruf('engines'), ruf('filters_info')]);
    const w = info.settings, setze = (key, value) => { w[key] = value; return ruf('ui_set', { key, value }); };
    const zeile = (titel, text, was) => el('div', { class: 'zeile' }, el('div', { class: 'txt' }, el('div', {}, titel), el('small', {}, text)), was);
    const schalter = (key, titel, text) => { const s = el('button', { class: 'schalter' + (w[key] ? ' an' : ''), onclick: () => { setze(key, !w[key]); s.classList.toggle('an', w[key]); } }, el('i')); return zeile(titel, text, s); };
    const wahl = (key, titel, text, l) => zeile(titel, text, el('select', { onchange: e => setze(key, e.target.value) }, l.map(([v, n]) => el('option', { value: v, selected: w[key] === v }, n))));
    const stand = u => u ? 'Stand: ' + new Date(u).toLocaleString('de') : 'Mitgelieferter Stand';
    const alter = el('small', {}, stand(filter.updated));
    seite.append(el('h1', {}, 'Einstellungen'),
        el('h2', {}, 'Allgemein'), el('div', { class: 'karte' },
            wahl('engine', 'Suchmaschine', 'Für Eingaben in der Adressleiste', suche.map(e => [e.id, e.name])),
            wahl('theme', 'Aussehen', 'Hell, dunkel oder wie Windows', [['dark', 'Dunkel'], ['light', 'Hell'], ['auto', 'System']]),
            schalter('restore', 'Tabs wiederherstellen', 'Beim Start dort weitermachen, wo du aufgehört hast'),
            schalter('suggestions', 'Suchvorschläge', 'Sendet Eingaben beim Tippen an die Suchmaschine'),
            schalter('pur_dock_on', 'Schwebende Leiste auf Webseiten', 'Als kleiner Griff, der sich öffnet, wenn du ihn berührst')),
        el('h2', {}, 'Schutz'), el('div', { class: 'karte' },
            schalter('adblock', 'Werbung und Tracker blockieren', info.blocked.toLocaleString('de') + ' Anfragen bisher blockiert'),
            el('div', { class: 'zeile' }, el('div', { class: 'txt' }, el('div', {}, filter.lists.length + ' Filterlisten'), alter), knopf('Aktualisieren', async e => {
                const b = e.currentTarget; b.textContent = 'Lädt …';
                try { alter.textContent = stand((await ruf('filters_update')).updated); } finally { b.textContent = 'Aktualisieren'; }
            })),
            zeile('Browserdaten löschen', 'Cookies, Zwischenspeicher und Anmeldungen in diesem Browser', sicher('Löschen', async () => { await ruf('ui_clear'); await ruf('ui_toast', { text: 'Browserdaten gelöscht' }); }))),
        el('h2', {}, 'Daten'), el('div', { class: 'karte' },
            zeile('Passwörter', 'Tresor öffnen und verwalten', knopf('Öffnen', () => { location.href = 'oxide://tresor/'; })),
            zeile('Aus anderem Browser übernehmen', 'Verlauf, Lesezeichen und Passwörter', knopf('Öffnen', () => { location.href = 'oxide://import/'; }))),
        el('h2', {}, 'Über'), el('div', { class: 'karte' },
            zeile('Oxide Pur ' + info.version, 'Eigene Engine, komplett in Rust. Sucht alle drei Stunden nach neuen Versionen', knopf('Nach Update suchen', () => ruf('ui_update')))));
})();
