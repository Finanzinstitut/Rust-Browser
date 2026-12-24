// Erkennt Login-Formulare und füllt sie auf Zuruf des Hosts aus. `__oxform(msg)` meldet Ereignisse.
// Zugangsdaten gelangen nur nach ausdrücklicher Auswahl durch den Nutzer hierher.
const visible = e => e.offsetWidth > 0 && e.offsetHeight > 0 && !e.disabled && !e.readOnly;
const userSel = 'input[autocomplete~="username"],input[type="email"],input[type="text"],input[type="tel"],input:not([type])';
const findLogin = () => {
    const pw = [...document.querySelectorAll('input[type="password"]')].find(visible);
    const scope = pw?.form ?? document;
    const candidates = [...scope.querySelectorAll(userSel)].filter(visible);
    let user = null;
    if (pw) {
        user = candidates.filter(e => e.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING).pop() ?? null;
    } else {
        user = candidates.find(e => /username|email/.test(e.autocomplete) || /user|login|e-?mail/i.test(e.name + e.id)) ?? null;
    }
    return { pw, user };
};
// '' = kein Formular, 'user' = nur Benutzername (mehrstufige Anmeldung), 'pw' = mit Passwort
const kind = ({ pw, user }) => (pw ? 'pw' : user && /username/.test(user.autocomplete) ? 'user' : '');
let reported = '';
const report = () => {
    const now = kind(findLogin());
    if (now === reported) return;
    reported = now;
    if (now) __oxform({ t: 'login' });
};
addEventListener('focusin', e => {
    const found = findLogin();
    if (kind(found) && (e.target === found.pw || e.target === found.user)) __oxform({ t: 'field' });
}, true);
let lastUser = '', lastSent = '';
const capture = () => {
    const { pw, user } = findLogin();
    if (user?.value) lastUser = user.value;
    if (!pw?.value) return;
    const key = lastUser + '\0' + pw.value;
    if (key === lastSent) return;
    lastSent = key;
    __oxform({ t: 'submit', u: user?.value || lastUser, p: pw.value });
};
addEventListener('submit', capture, true);
addEventListener('click', e => { if (e.isTrusted && e.target.closest?.('button,input[type="submit"],[role="button"]')) capture(); }, true);
addEventListener('keydown', e => { if (e.isTrusted && e.key === 'Enter') capture(); }, true);
const watch = () => {
    report();
    let queued = false;
    new MutationObserver(() => {
        if (queued) return;
        queued = true;
        setTimeout(() => { queued = false; report(); }, 400);
    }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'style', 'hidden', 'type'] });
};
if (document.readyState === 'loading') addEventListener('DOMContentLoaded', watch); else watch();
