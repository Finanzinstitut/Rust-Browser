(async () => {
    const fertig = r => ruf('ui_toast', { text: `Übernommen: ${r.passwords} Passwörter, ${r.history} Verlaufseinträge, ${r.bookmarks} Lesezeichen` });
    const da = await ruf('import_detect');
    seite.append(el('h1', {}, 'Aus anderem Browser übernehmen'),
        el('h2', {}, da.length ? 'Auf diesem PC gefunden: Verlauf und Lesezeichen' : 'Auf diesem PC wurde kein anderer Browser gefunden'));
    if (da.length) seite.append(el('div', { class: 'karte' }, da.map(p => el('div', { class: 'zeile' }, zeichen(p.browser), el('div', { class: 'txt' }, el('div', {}, p.browser), el('small', {}, p.profile)), knopf('Übernehmen', async e => { const b = e.currentTarget; b.textContent = 'Läuft …'; try { await fertig(await ruf('import_profile', { path: p.path })); b.textContent = 'Fertig'; } catch (x) { b.textContent = 'Übernehmen'; throw x; } }, 'wichtig')))));
    seite.append(el('h2', {}, 'Passwörter und Dateien'), el('div', { class: 'karte' }, el('div', { class: 'zeile' }, el('div', { class: 'zeichen schlicht' }, symbol('datei')), el('div', { class: 'txt' }, el('div', {}, 'Datei importieren'), el('small', {}, 'Passwort-CSV, Lesezeichen-HTML, Google Takeout (ZIP oder JSON)')), knopf('Auswählen', async () => { const r = await ruf('ui_pick'); if (r) await fertig(r); }, 'wichtig'))),
        el('p', { style: 'margin:18px 8px;font-size:13.5px' }, 'Passwörter gibt jeder Browser nur nach deiner Bestätigung als CSV-Datei heraus: Chrome, Edge, Brave und Opera unter Einstellungen, Passwörter, Exportieren; Firefox unter about:logins. Öffne vorher den Tresor und lösche die CSV-Datei danach, sie ist unverschlüsselt.'));
})();
