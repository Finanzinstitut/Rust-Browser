// Prüft das Filterskript in echtem Chromium: node tests/web/content.test.js <page_script-binary>
const { execFileSync } = require('node:child_process');
const assert = require('node:assert');
const { chromium } = require('playwright');

(async () => {
    const script = execFileSync(process.argv[2], ['https://example.test/', __dirname + '/rules.txt'], { encoding: 'utf8' });
    const browser = await chromium.launch();
    const page = await browser.newPage();
    await page.addInitScript(`(()=>{const __oxq=(c,i,x,cb)=>cb(c.includes('generic-banner')?'.generic-banner{display:none!important}':'');\n${script}\n})()`);
    await page.route('https://example.test/', r => r.fulfill({
        // Strenge CSP: kosmetische Filter müssen trotzdem greifen.
        headers: { 'content-type': 'text/html', 'content-security-policy': "default-src 'none'; script-src 'nonce-x'; style-src 'nonce-x'" },
        body: `<style nonce=x>.fix{position:fixed}</style><script nonce=x>window.adsAllowed=true;window.seen=window.adsAllowed</script>
        <div id=a class=host-ad>ad</div><div id=b class=card>Anzeige: kaufen</div><div id=c class=card>Artikel</div>
        <div id=d><p><span class=label>Sponsored</span></p></div><div id=e class=inline>x</div><div id=f class=gone>x</div>
        <div id=g class=sticky>x</div><div id=h class=fix>Newsletter abonnieren</div><div id=i class=fix>Menü</div>`,
    }));
    await page.goto('https://example.test/');
    await page.evaluate(() => {
        const d = document.createElement('div'); d.id = 'late'; d.innerHTML = '<div id=n class=generic-banner>x</div><div id=m class=card>Anzeige</div>';
        document.body.append(d);
    });
    await page.waitForTimeout(300);
    const shown = await page.evaluate(() => Object.fromEntries('abcdefghinm'.split('').map(i => {
        const e = document.getElementById(i);
        return [i, e ? getComputedStyle(e).display !== 'none' : null];
    })));
    assert.deepStrictEqual(shown, { a: false, b: false, c: true, d: false, e: true, f: null, g: true, h: false, i: true, n: false, m: false });
    assert.strictEqual(await page.evaluate(() => getComputedStyle(document.getElementById('e')).opacity), '0.5');
    assert.strictEqual(await page.evaluate(() => document.getElementById('g').className), '');
    assert.strictEqual(await page.evaluate(() => window.seen), false, 'Scriptlet muss vor Seitenskripten laufen');
    await browser.close();
    console.log('content.js ok');
})().catch(e => { console.error(e); process.exit(1); });
