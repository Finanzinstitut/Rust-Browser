// Führt JavaScript in einer Webview von Oxide aus: node cdp.mjs ui|<Teil der Adresse> <Code>
const [where, code] = process.argv.slice(2);
const want = t => t.type === 'page' && (where === 'ui' ? t.url.startsWith('http://oxide.localhost') : t.url.includes(where));
let target;
for (let i = 0; i < 40 && !target; i++) {
    const list = await fetch('http://127.0.0.1:9333/json').then(r => r.json()).catch(() => []);
    target = list.find(want);
    if (!target) await new Promise(r => setTimeout(r, 500));
}
if (!target) { console.log('KEINE WEBVIEW ' + where); process.exit(1); }
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise(r => { ws.onopen = r; });
ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression: `(async()=>{${code}})()`, awaitPromise: true, returnByValue: true } }));
const reply = await new Promise(r => { ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id === 1) r(m); }; setTimeout(() => r({ result: { exceptionDetails: { text: 'Zeit abgelaufen' } } }), 60000); });
const { result, exceptionDetails: bad } = reply.result ?? {};
console.log(bad ? 'FEHLER ' + (bad.exception?.description ?? bad.exception?.value ?? bad.text) : typeof result.value === 'string' ? result.value : JSON.stringify(result.value ?? null));
process.exit(bad ? 1 : 0);
