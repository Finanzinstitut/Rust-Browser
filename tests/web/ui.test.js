// Fährt die Desktop-Oberfläche in Chromium mit nachgestelltem Rust-Teil durch.
// Aufruf: node tests/web/ui.test.js [ordner-für-screenshots]
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');
const ui = path.join(__dirname, '../../crates/desktop/ui');
const out = process.argv[2];

const mock = () => {
    const log = (window.calls = []);
    const db = {
        vault: { exists: false, unlocked: false }, pw: '', logins: [],
        history: ['https://www.heise.de/|heise online', 'https://de.wikipedia.org/wiki/Rust|Rust – Wikipedia', 'https://www.youtube.com/|YouTube', 'https://github.com/|GitHub', 'https://www.tagesschau.de/|tagesschau.de', 'https://www.reddit.com/|Reddit', 'https://www.zdf.de/|ZDF', 'https://maps.google.com/|Google Maps']
            .map((s, i) => ({ url: s.split('|')[0], title: s.split('|')[1], last: Date.now() - i * 5e6, visits: 9 - i })),
    };
    const st = (window.st = { tabs: [{ id: 1, url: '', title: '' }], active: 1, bookmarked: false, shield: true, blocked_total: 48213, maximized: false });
    const push = () => window.__event('state', structuredClone(st));
    const need = () => { if (!db.vault.unlocked) throw 'vault_locked'; };
    const api = {
        settings: () => ({}), set: () => null, filters_update: () => ({ updated: Date.now() }), filters_info: () => ({ lists: Array(16).fill('Liste'), updated: null }),
        engines: () => [{ id: 'duckduckgo', name: 'DuckDuckGo' }, { id: 'google', name: 'Google' }], top_sites: a => db.history.slice(0, a.limit),
        history: () => db.history, history_delete: () => null, suggest: () => db.history.slice(0, 2).map(v => ({ kind: 'history', ...v })), suggest_remote: a => [a.query + ' lernen', a.query + ' programmiersprache'],
        bookmarks: () => [{ url: 'https://crates.io/', title: 'crates.io', folder: '' }, { url: 'https://doc.rust-lang.org/', title: '<img src=x onerror=window.pwned=1>', folder: 'Rust' }],
        bookmark_toggle: () => true, resolve: a => (a.input.includes('.') ? 'https://' + a.input + '/' : 'https://duckduckgo.com/?q=' + a.input),
        vault_state: () => db.vault, vault_create: a => { if (a.password.length < 8) throw 'password_too_short'; db.pw = a.password; db.vault = { exists: true, unlocked: true }; }, vault_lock: () => { db.vault.unlocked = false; },
        vault_unlock: a => { if (a.password !== db.pw) throw 'wrong_password'; db.vault.unlocked = true; }, vault_list: () => { need(); return db.logins; }, vault_matches: () => { need(); return db.logins; },
        vault_audit: () => [{ id: 'b', weak: true, reused: true }], vault_should_save: () => (db.vault.unlocked ? 'new' : 'locked'), vault_store: a => { need(); db.logins.push({ id: 'n', url: a.url, title: '', username: a.username }); },
        password_strength: a => Math.min(4, Math.floor(a.password.length / 4)), password_generate: () => 'xK9#mVq2-TzR7wPn4_Lb',
        import_detect: () => [{ browser: 'Google Chrome', profile: 'Privat', path: 'C:/a' }, { browser: 'Firefox', profile: 'default-release', path: 'C:/b' }], import_profile: () => ({ passwords: 0, history: 12034, bookmarks: 211 }),
        'host.ready': () => { setTimeout(push); return false; }, 'host.about': () => ({ version: '0.1.0', blocked_total: st.blocked_total }), 'host.downloads': () => [{ url: 'https://a.de/x', name: 'rechnung.pdf', state: 'done' }],
        'host.update_check': () => window.newer ?? null, 'host.update_install': () => null,
        'host.go': a => { Object.assign(st.tabs.find(t => t.id === st.active), { url: a.url, title: 'Beispielseite', back: true, blocked: 14 }); push(); },
        'host.tab_new': () => { const id = Math.max(...st.tabs.map(t => t.id)) + 1; st.tabs.push({ id, url: '', title: '' }); st.active = id; push(); },
        'host.tab_close': a => { st.tabs = st.tabs.filter(t => t.id !== a.id); if (st.active === a.id) st.active = st.tabs.at(-1).id; push(); },
        'host.tab_select': a => { st.active = a.id; push(); }, 'host.overlay': a => { if (a.on) window.__event('snapshot', window.shot); },
    };
    window.db = db;
    window.ipc = { postMessage: s => { const { id, method, args } = JSON.parse(s); log.push([method, args]); setTimeout(() => { try { window.__reply(id, true, api[method]?.(args) ?? null); } catch (e) { window.__reply(id, false, e); } }); } };
};

(async () => {
    const browser = await chromium.launch();
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 });
    page.setDefaultTimeout(6000);
    const problems = [];
    page.on('pageerror', e => problems.push(e.message));
    page.on('console', m => { if (m.type() === 'error') problems.push(m.text()); });
    await page.route('https://ui.test/**', r => {
        const f = new URL(r.request().url()).pathname.slice(1) || 'index.html';
        const type = { html: 'text/html', css: 'text/css', js: 'text/javascript' }[f.split('.').pop()];
        r.fulfill({ body: fs.readFileSync(path.join(ui, f)), headers: { 'content-type': type + '; charset=utf-8', 'content-security-policy': "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: https: http:" } });
    });
    await page.addInitScript(mock);
    const shot = async n => { await page.waitForTimeout(750); if (out) await page.screenshot({ path: `${out}/${n}.png` }); };
    const called = m => page.evaluate(m => window.calls.filter(c => c[0] === m).length, m);
    const input = page.locator('.panel input');

    await page.goto('https://ui.test/');
    await page.waitForSelector('#clock span');
    await shot('1-start');

    await page.click('#ntpsearch');
    await input.pressSequentially('rust', { delay: 20 });
    await page.waitForSelector('.row >> text=rust programmiersprache');
    await shot('2-palette');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.querySelector('#urltext').textContent.startsWith('heise.de'));
    assert.strictEqual(await page.locator('#shield span').textContent(), '14');

    // Seite mit "Foto" im Hintergrund: Milchglas über echtem Inhalt.
    await page.evaluate(() => {
        const c = Object.assign(document.createElement('canvas'), { width: 1268, height: 700 }), g = c.getContext('2d');
        g.fillStyle = '#fff'; g.fillRect(0, 0, 1268, 700);
        ['#d32', '#07c', '#fb0', '#2a7', '#608'].forEach((f, i) => { g.fillStyle = f; g.fillRect(60 + i * 235, 60, 205, 260); g.fillStyle = '#222'; for (let y = 0; y < 9; y++) g.fillRect(60 + i * 235, 350 + y * 30, 205 - (y % 3) * 40, 12); });
        window.shot = c.toDataURL('image/jpeg');
    });
    await page.keyboard.press('Control+h');
    await page.waitForSelector('.panel .row');
    await shot('3-verlauf');

    // Tresor einrichten, falsches und richtiges Entsperren.
    await page.click('#dock [data-id=vault]');
    await page.waitForSelector('text=Passwort-Tresor einrichten');
    await input.nth(0).fill('kurz'); await input.nth(1).fill('kurz');
    await page.click('text=Tresor anlegen');
    await page.waitForSelector('text=Mindestens 8 Zeichen');
    await input.nth(0).fill('langes passwort'); await input.nth(1).fill('langes passwort');
    await shot('4-tresor-anlegen');
    await page.evaluate(() => { window.db.logins = [{ id: 'a', url: 'https://github.com', username: 'ferris' }, { id: 'b', url: 'https://www.amazon.de', username: 'ferris@example.com' }, { id: 'c', url: 'https://accounts.google.com', username: 'ferris@example.com' }]; });
    await page.click('text=Tresor anlegen');
    await page.waitForSelector('.row >> text=github.com');
    await shot('5-tresor');
    await page.click('[title="Tresor sperren"]');
    await page.waitForSelector('text=Tresor entsperren');
    await input.fill('falsch falsch');
    await page.keyboard.press('Enter');
    await page.waitForSelector('text=Falsches Master-Passwort');

    // HTML in Titeln darf nie ausgeführt werden.
    await page.click('#dock [data-id=bookmarks]');
    await page.waitForSelector('.row >> text=<img src=x');
    assert.strictEqual(await page.evaluate(() => window.pwned), undefined);
    await page.click('#dock [data-id=import]');
    await page.waitForSelector('text=default-release');
    await shot('6-import');
    await page.click('#dock [data-id=settings]');
    await page.waitForSelector('text=16 Filterlisten');
    await shot('7-einstellungen');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.panel'));

    // Login speichern, während der Tresor gesperrt ist: erst entsperren, dann speichern.
    await page.evaluate(() => window.__event('login_submit', { url: 'https://www.heise.de/', username: 'neu', password: 'geheim' }));
    await page.waitForSelector('#card.show');
    // Die Weiterleitung nach dem Anmelden darf die Frage nicht schließen.
    await page.evaluate(() => { window.__event('document', { tab: window.st.active }); window.__event('state', { ...window.st, tabs: window.st.tabs.map(t => ({ ...t, url: 'https://www.heise.de/danach' })) }); });
    await page.waitForTimeout(100);
    await shot('8-speichern');
    await page.click('#card .pri');
    await page.waitForSelector('text=Tresor entsperren');
    await input.fill('langes passwort');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.db.logins.some(l => l.username === 'neu'));
    await page.waitForFunction(() => !document.querySelector('#card.show') && !document.querySelector('.panel'));

    // Das Formular meldet sich, bevor die neue Adresse in der Leiste ankommt: Die Karte bleibt trotzdem.
    await page.evaluate(() => {
        const tab = window.st.active, url = 'https://www.heise.de/login';
        window.__event('document', { tab });
        window.__event('login_form', { tab, url });
        window.__event('state', { ...window.st, tabs: window.st.tabs.map(t => ({ ...t, url })) });
    });
    await page.waitForTimeout(300);
    assert.ok(await page.locator('#card.show').count(), 'Karte nach Adresswechsel');
    await page.click('#key');
    await page.waitForFunction(() => !document.querySelector('#card.show'));

    // Ausfüllen von selbst: offener Tresor trägt sofort ein; bei mehreren Konten bleibt die Auswahl stehen.
    const fills = () => page.evaluate(() => window.calls.filter(c => c[0] === 'host.fill').map(c => c[1]));
    const form = (logins, unlocked) => page.evaluate(([logins, unlocked]) => {
        const tab = window.st.active, url = 'https://www.heise.de/login';
        window.calls.length = 0; window.db.logins = logins; window.db.vault.unlocked = unlocked;
        window.__event('document', { tab }); window.__event('login_form', { tab, url });
    }, [logins, unlocked]);
    const lena = { id: 'l', url: 'https://heise.de', username: 'lena@web.de', auto: true }, max = { id: 'm', url: 'https://heise.de', username: 'max', auto: true };
    await form([lena], true);
    await page.waitForTimeout(200);
    assert.deepStrictEqual(await fills(), [{ id: 'l', auto: true }]);
    assert.strictEqual(await page.locator('#card.show').count(), 0, 'ein Konto: keine Rückfrage');
    await form([lena, max], true);
    await page.waitForSelector('#card.show >> text=eingesetzt');
    await page.click('#card >> text=max');
    await page.waitForFunction(() => !document.querySelector('#card.show'));
    assert.deepStrictEqual(await fills(), [{ id: 'l', auto: true }, { id: 'm' }]);
    // Im zweiten Schritt der Anmeldung gilt das gewählte Konto weiter.
    await form([lena, max], true);
    await page.waitForSelector('#card.show >> text=eingesetzt');
    assert.deepStrictEqual(await fills(), [{ id: 'm', auto: true }]);
    // Nachbarseite derselben Domain: nur auf Klick.
    await form([{ ...lena, auto: false }], true);
    await page.waitForSelector('#card.show >> text=lena@web.de');
    assert.deepStrictEqual(await fills(), []);
    // Gesperrt: Karte erscheint, nach dem Öffnen wird eingetragen.
    await form([lena], false);
    await page.waitForSelector('#card.show >> text=Tresor öffnen');
    assert.deepStrictEqual(await fills(), []);
    await shot('11-gesperrt');
    await page.locator('#card input').fill('langes passwort');
    await page.click('#card >> text=Tresor öffnen');
    await page.waitForFunction(() => !document.querySelector('#card.show'));
    assert.deepStrictEqual(await fills(), [{ id: 'l', auto: true }]);

    // Neue Version: Karte, Fortschritt, Fehler, zweiter Versuch
    await page.evaluate(() => { window.newer = { version: '9.1.0', notes: 'Alles neu' }; return lookForUpdate(); });
    await page.waitForSelector('text=Oxide 9.1.0 ist da');
    await page.click('text=Jetzt aktualisieren');
    await page.evaluate(() => window.__event('update_progress', 40));
    await shot('10-update');
    await page.waitForSelector('text=Startet neu …');
    await page.click('#card .top button');
    await page.evaluate(() => { window.newer = null; });

    // Tabs
    await page.keyboard.press('Control+t');
    await page.waitForFunction(() => document.querySelectorAll('.tab').length === 2);
    assert.ok(await page.locator('#ntp.show').count());
    await page.keyboard.press('Control+Tab');
    await page.waitForFunction(() => !document.querySelector('#ntp.show'));
    await page.keyboard.press('Control+f');
    await page.locator('#infobar input').fill('wort');
    await page.waitForFunction(() => window.calls.some(c => c[0] === 'host.find' && c[1].text === 'wort'));
    assert.ok(await called('host.layout') >= 1); // Nur die Suche verschiebt die Seite
    await page.evaluate(() => { document.documentElement.classList.add('light'); window.__event('state', { ...window.st, active: 2 }); });
    await shot('9-hell');
    assert.deepStrictEqual(problems, []);
    await browser.close();
    console.log('ui ok');
})().catch(e => { console.error(e); process.exit(1); });
