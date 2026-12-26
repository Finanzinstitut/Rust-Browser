const pw = (platz, ganz = 'current-password') => {
    const [box, i] = feld('schloss', { type: 'password', placeholder: platz, autocomplete: ganz });
    box.append(klein('auge', 'Anzeigen', () => { i.type = i.type === 'password' ? 'text' : 'password'; }));
    return [box, i];
};
const guete = i => {
    const b = el('i', { style: 'width:0' });
    i.addEventListener('input', async () => { const n = i.value ? await ruf('password_strength', { password: i.value }) + 1 : 0; b.style.width = n * 20 + '%'; });
    return el('div', { class: 'balken' }, b);
};
async function tuer(gibtEs) {
    const [box, a] = pw('Master-Passwort'), [box2, b] = pw('Master-Passwort wiederholen'), msg = el('div', { class: 'warnung' });
    const worte = { wrong_password: 'Falsches Master-Passwort', password_too_short: 'Mindestens 8 Zeichen verwenden', password_weak: 'Dieses Master-Passwort ist zu leicht zu erraten', too_many_attempts: 'Zu viele Versuche, bitte kurz warten' };
    const los = async () => {
        if (!gibtEs && a.value !== b.value) { msg.textContent = 'Die Passwörter stimmen nicht überein'; return; }
        ok.textContent = 'Einen Moment …';
        try { await ruf(gibtEs ? 'vault_unlock' : 'vault_create', { password: a.value }); zeigen(); }
        catch (e) { msg.textContent = worte[e.message] ?? e.message; ok.textContent = gibtEs ? 'Öffnen' : 'Tresor anlegen'; karte.style.animation = 'none'; void karte.offsetWidth; karte.style.animation = 'wackeln .4s'; a.select(); }
    };
    const ok = knopf(gibtEs ? 'Öffnen' : 'Tresor anlegen', los, 'wichtig');
    const karte = el('div', { class: 'karte weit form', style: 'max-width:460px;margin:12vh auto 0' }, el('h2', {}, gibtEs ? 'Tresor öffnen' : 'Passwort-Tresor einrichten'),
        el('p', {}, gibtEs ? 'Derselbe Tresor wie im bisherigen Oxide.' : 'Deine Passwörter bleiben auf diesem Gerät und werden mit deinem Master-Passwort verschlüsselt. Es lässt sich nicht zurücksetzen, merk es dir gut.'),
        box, !gibtEs && guete(a), !gibtEs && box2, msg, el('div', { class: 'enden' }, ok));
    karte.onkeydown = e => { if (e.key === 'Enter' && e.target.tagName === 'INPUT') los(); };
    seite.replaceChildren(karte);
    a.focus();
}
async function bearbeiten(id) {
    const l = id ? await ruf('vault_get', { id }) : { url: '', title: '', username: '', password: '', note: '' };
    const [b1, u] = feld(null, { placeholder: 'Adresse, z. B. beispiel.de', value: l.url }), [b2, n] = feld(null, { placeholder: 'E-Mail oder Benutzername', value: l.username }), [b3, p] = pw('Passwort', 'off'), [b4, t] = feld(null, { placeholder: 'Notiz', value: l.note ?? '' });
    p.value = l.password;
    b3.append(klein('wuerfel', 'Sicheres Passwort erzeugen', async () => { p.value = await ruf('password_generate', { length: 20, symbols: true }); p.type = 'text'; }));
    seite.replaceChildren(el('h1', {}, id ? 'Eintrag bearbeiten' : 'Neuer Eintrag'), el('div', { class: 'karte weit form' }, b1, b2, b3, guete(p), b4, el('div', { class: 'enden' },
        id && sicher('Löschen', async () => { await ruf('vault_delete', { id }); zeigen(); }), knopf('Abbrechen', zeigen), knopf('Speichern', async () => {
            const url = /^https?:/.test(u.value) ? u.value : 'https://' + u.value.trim();
            await ruf('vault_save', { login: { ...l, url, title: l.title || ort(url), username: n.value, password: p.value, note: t.value } });
            zeigen();
        }, 'wichtig'))));
}
async function zeigen() {
    const s = await ruf('vault_state');
    if (!s.unlocked) return tuer(s.exists);
    const alle = await ruf('vault_list'), schwach = new Map((await ruf('vault_audit').catch(() => [])).map(a => [a.id, a]));
    const [box, q] = feld('suche', { placeholder: `${alle.length} Einträge durchsuchen` }), liste = el('div');
    seite.replaceChildren(el('div', { class: 'kopf' }, el('h1', {}, 'Passwörter'), box, knopf('Neu', () => bearbeiten(), 'wichtig'), klein('schloss', 'Tresor schließen', async () => { await ruf('vault_lock'); zeigen(); })), liste);
    const malen = () => {
        const w = q.value.toLowerCase(), l = alle.filter(e => !w || (e.url + e.username + e.title).toLowerCase().includes(w)).slice(0, 300);
        liste.replaceChildren(l.length ? el('div', { class: 'karte' }, l.map(e => {
            const a = schwach.get(e.id), hinweis = a && (a.weak || a.score < 2 ? 'schwach' : a.reused || a.uses > 1 ? 'mehrfach' : '');
            return el('div', { class: 'zeile', onclick: versuch(() => bearbeiten(e.id)) }, zeichen(ort(e.url)), el('div', { class: 'txt' }, el('div', {}, e.title || ort(e.url)), el('small', {}, e.username || 'Ohne Benutzername')), hinweis && el('span', { class: 'marke' }, hinweis),
                klein('kopie', 'Passwort kopieren', async () => { await ruf('ui_copy', { text: (await ruf('vault_get', { id: e.id })).password }); await ruf('ui_toast', { text: 'Passwort kopiert' }); }));
        })) : leer('schluessel', alle.length ? 'Nichts gefunden' : 'Noch leer. Oxide bietet an zu speichern, sobald du dich irgendwo anmeldest.'));
    };
    q.oninput = malen;
    malen();
}
zeigen();
