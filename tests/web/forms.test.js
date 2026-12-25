// Prüft Erkennen und Ausfüllen von Login-Formularen in echtem Chromium: node tests/web/forms.test.js
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');
const asset = n => fs.readFileSync(path.join(__dirname, '../../crates/core/assets', n), 'utf8');

(async () => {
    const browser = await chromium.launch();
    /** Öffnet `html` unter `url`, füllt aus, sobald sich ein Formular meldet, und liefert Meldungen und Felder. */
    const run = async (url, html, { auto = true, before, after } = {}) => {
        const page = await browser.newPage();
        const seen = [];
        await page.exposeFunction('__said', m => seen.push(m.t));
        await page.addInitScript(`(()=>{const __oxform=m=>__said(m);${asset('forms.js')}\n})()`);
        await page.route('**/*', r => r.fulfill({ contentType: 'text/html', body: '<!doctype html>' + html }));
        await page.goto(url);
        if (before) await page.evaluate(before);
        await page.waitForTimeout(80);
        const fill = asset('fill.js').replace('__AUTO__', auto).replace('__USER__', '"lena@web.de"').replace('__PASS__', '"geheim"');
        if (seen.includes('login') || !auto) await page.evaluate(fill);
        if (after) { await page.evaluate(after); await page.waitForTimeout(1400); }
        const values = await page.evaluate(() => [...document.querySelectorAll('input')].map(i => i.value).join('|'));
        await page.close();
        return `${seen.includes('login') ? 'form' : '-'} ${values}`;
    };
    const pw = '<input type=password name=p>', cases = [
        ['Name und Passwort', 'https://a.test/', `<input type=search value=x><form><input name=n>${pw}</form>`, 'form x|lena@web.de|geheim'],
        ['nur E-Mail, Login-Seite', 'https://a.test/login', '<form><input type=email></form>', 'form lena@web.de'],
        ['erster Schritt mit Suchfeld davor', 'https://accounts.a.test/', '<input name=q><form><input name=identifier autocomplete="username webauthn"></form>', 'form |lena@web.de'],
        ['zweiter Schritt', 'https://a.test/login', pw, 'form geheim'],
        ['Newsletter', 'https://a.test/artikel', '<form action=/newsletter><input type=email></form>', '- '],
        ['Registrieren', 'https://a.test/register', `<form><input type=email>${pw}${pw}</form>`, 'form ||'],
        ['neues Passwort', 'https://a.test/', '<form><input type=email><input type=password autocomplete=new-password></form>', 'form |'],
        ['anderer Name steht schon da', 'https://a.test/', `<form><input name=n value=max>${pw}</form>`, 'form max|'],
        ['Passwort steht schon da', 'https://a.test/', '<form><input name=n><input type=password value=da></form>', 'form |da'],
        ['Seite leert ihre Felder', 'https://a.test/', `<form><input name=n>${pw}</form>`, 'form lena@web.de|geheim', { after: () => document.querySelectorAll('input').forEach(i => { i.value = ''; }) }],
        ['Klick überschreibt', 'https://a.test/', `<form><input name=n value=max>${pw}</form>`, 'form lena@web.de|geheim', { auto: false }],
    ];
    const got = await Promise.all(cases.map(c => run(c[1], c[2], c[4])));
    got.forEach((g, i) => assert.strictEqual(g, cases[i][3], cases[i][0]));
    await browser.close();
    console.log('forms ok', got.length);
})().catch(e => { console.error(e.message); process.exit(1); });
