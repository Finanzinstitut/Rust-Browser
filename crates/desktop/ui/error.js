// Ersetzt die Fehlerseite von Servo durch eine lesbare deutsche.
(() => {
    const why = document.body.innerText.replace(/^.*?:\s*/, '').trim();
    const el = (tag, css, text) => { const e = document.createElement(tag); e.style.cssText = css; e.textContent = text; return e; };
    document.title = 'Nicht erreichbar';
    document.documentElement.style.cssText = 'height:100%;background:#110d1c';
    document.body.style.cssText = 'margin:0;height:100vh;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;font:16px/1.6 "Segoe UI Variable","Segoe UI",system-ui,sans-serif;color:#cfc8de;text-align:center';
    const again = el('button', 'margin-top:14px;padding:11px 22px;border:0;border-radius:14px;font:600 15px "Segoe UI",system-ui;color:#fff;background:linear-gradient(120deg,#ff7a5c,#e64f8a 60%,#a55bff);cursor:pointer', 'Noch einmal versuchen');
    again.onclick = () => location.reload();
    document.body.replaceChildren(el('h1', 'margin:0;font-size:30px;font-weight:600;color:#fff', 'Diese Seite ist nicht erreichbar'),
        el('p', 'margin:0;max-width:46ch', `${location.hostname} antwortet nicht. Prüfe die Adresse und deine Internetverbindung.`), el('small', 'opacity:.55;max-width:70ch', why), again);
})();
