'use strict';
// Oberfläche der Desktop-App. Sämtliche Fremddaten (Titel, Adressen …) werden ausschließlich als
// Text gesetzt, nie als HTML: dieses Dokument darf den Tresor bedienen.

// ---------- Verbindung zum Rust-Teil ----------
const pending = new Map();
let seq = 0;
const send = (method, args = {}) => new Promise((ok, fail) => {
    const id = ++seq;
    pending.set(id, { ok, fail });
    window.ipc.postMessage(JSON.stringify({ id, method, args }));
});
const host = (m, a) => send('host.' + m, a);
window.__reply = (id, good, value) => {
    const p = pending.get(id);
    pending.delete(id);
    if (good) p?.ok(value); else p?.fail(new Error(value));
};

const errors = {
    wrong_password: 'Falsches Master-Passwort', password_too_short: 'Mindestens 8 Zeichen verwenden',
    password_weak: 'Dieses Master-Passwort ist zu leicht zu erraten', file_too_large: 'Die Datei ist zu groß', corrupt: 'Dieser Eintrag ist beschädigt',
    too_many_attempts: 'Zu viele Versuche, bitte kurz warten', vault_locked: 'Der Tresor ist gesperrt',
    unknown_format: 'Dieses Dateiformat kenne ich nicht', nothing_found: 'In der Datei war nichts zum Importieren',
    wrong_site: 'Dieses Login gehört zu einer anderen Seite',
};
const say = e => errors[e.message] ?? e.message;

// ---------- DOM-Helfer ----------
const $ = s => document.querySelector(s);
const h = (tag, props = {}, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
        if (v === undefined || v === null || v === false) continue;
        if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
        else if (k === 'class') e.className = v;
        else if (k === 'style') { for (const [p, x] of Object.entries(v)) e.style.setProperty(p, x); }
        else if (k in e && k !== 'list') e[k] = v;
        else e.setAttribute(k, v);
    }
    e.append(...kids.flat().filter(k => k !== null && k !== undefined && k !== false));
    return e;
};
const paths = {
    back: 'M15 5l-7 7 7 7', fwd: 'M9 5l7 7-7 7', reload: 'M20 12a8 8 0 1 1-2.5-5.8M20 3v5h-5', stop: 'M6 6l12 12M18 6L6 18', plus: 'M12 5v14M5 12h14',
    x: 'M5 5l14 14M19 5L5 19', min: 'M4 12h16', max: 'M5 5h14v14H5z', shield: 'M12 3l7.5 3v5.5c0 4.6-3.1 8-7.5 9.5-4.4-1.5-7.500-4.900-7.500-9.500V6z',
    star: 'M12 3.500l2.600 5.400 5.900.800-4.300 4.100 1 5.900L12 16.900l-5.200 2.800 1-5.900L3.500 9.700l5.900-.800z', down: 'M12 4v11M7 11l5 5 5-5M5 20h14',
    key: 'M8 11a5 5 0 1 1 0 10 5 5 0 0 1 0-10M11.7 12.300L20.500 3.500M16 8l3 3M18.500 5.500l2 2', menu: 'M4 7h16M4 12h16M4 17h10',
    search: 'M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M20 20l-4-4', globe: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18',
    clock: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M12 7v5l3.500 2', home: 'M4 11l8-7 8 7v8.500h-5.500V14h-5v5.500H4z', gear: 'M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6M12 3v2.500M12 18.500V21M3 12h2.500M18.500 12H21M5.600 5.600l1.800 1.800M16.600 16.600l1.800 1.800M5.600 18.400l1.800-1.800M16.600 7.400l1.800-1.800',
    imp: 'M12 3v10M8 9.500l4 4 4-4M4 14v4.500A2.500 2.500 0 0 0 6.500 21h11a2.500 2.500 0 0 0 2.500-2.500V14', trash: 'M5 7h14M10 7V4.500h4V7M7 7l1 13h8l1-13', copy: 'M9 9h11v11H9zM5 15H4V4h11v1', eye: 'M2.500 12C6 6 18 6 21.500 12 18 18 6 18 2.500 12M12 9.500a2.500 2.500 0 1 1 0 5 2.500 2.500 0 0 1 0-5',
    lock: 'M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3', dice: 'M5 5h14v14H5zM9 9h.01M15 15h.01M12 12h.01M15 9h.01M9 15h.01', book: 'M6 4h12v16.500l-6-4-6 4z', fill: 'M4 20h4L19 9l-4-4L4 16z', file: 'M7 3h7l5 5v13H7zM14 3v5h5',
};
// Servo zeichnet Symbole ohne die Farben und Strichstärken aus dem Stylesheet; hier bekommen sie sie einzeln.
if (navigator.userAgent.includes('Servo')) {
    let wait = 0;
    const tint = () => {
        wait = 0;
        for (const s of document.querySelectorAll('svg.ic')) {
            const c = getComputedStyle(s), want = { stroke: c.color, fill: c.fill === 'none' ? 'none' : c.color, 'stroke-width': c.strokeWidth || '1.8', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' };
            for (const k in want) if (s.getAttribute(k) !== want[k]) s.setAttribute(k, want[k]);
        }
    };
    const soon = () => { wait ||= requestAnimationFrame(tint); };
    new MutationObserver(soon).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'disabled'] });
    addEventListener('transitionend', soon);
}
let iconNo = 0;
const icon = n => {
    const ns = 'http://www.w3.org/2000/svg';
    const s = document.createElementNS(ns, 'svg');
    s.setAttribute('viewBox', '0 0 24 24');
    s.setAttribute('class', 'ic');
    // Gleiche Bilder teilt sich Servo; verschwindet eines davon, sind sonst alle weg.
    s.setAttribute('data-n', ++iconNo);
    const p = document.createElementNS(ns, 'path');
    p.setAttribute('d', paths[n]);
    s.append(p);
    return s;
};
const ib = (n, title, onclick, cls = '') => h('button', { class: 'ib ' + cls, title, onclick }, icon(n));
const hostOf = url => { try { return new URL(url).hostname.replace(/^www\./, ''); } catch { return url; } };
const hue = s => [...s].reduce((a, c) => (a * 31 + c.charCodeAt(0)) >>> 0, 7) % 360;
const tint = s => `linear-gradient(140deg, hsl(${hue(s)} 78% 62%), hsl(${(hue(s) + 45) % 360} 72% 46%))`;
const avatar = (url, cls = 'av') => {
    const n = hostOf(url);
    return h('div', { class: cls, style: { background: tint(n) } }, (n[0] ?? '?').toUpperCase());
};
const toast = text => {
    const t = h('div', { class: 'toast' }, text);
    $('#toasts').append(t);
    floats();
    setTimeout(() => { t.classList.add('leave'); setTimeout(() => { t.remove(); floats(); }, 350); }, 2800);
};
const attempt = fn => async (...a) => { try { return await fn(...a); } catch (e) { toast(say(e)); } };
const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };
const when = ms => {
    const d = new Date(ms), today = new Date();
    return d.toDateString() === today.toDateString()
        ? d.toLocaleTimeString('de', { hour: '2-digit', minute: '2-digit' })
        : d.toLocaleDateString('de', { day: 'numeric', month: 'short', year: d.getFullYear() === today.getFullYear() ? undefined : 'numeric' });
};
/** Ziffern als Text neben SVGs: feste Buttons mit Icon bestücken. */
for (const [id, n] of Object.entries({ newtab: 'plus', back: 'back', fwd: 'fwd', reload: 'reload', dl: 'down', key: 'key', menu: 'menu', star: 'star' })) $('#' + id).append(icon(n));
['min', 'max', 'x'].forEach((n, i) => $('#winbtns').children[i].append(icon(n)));
const shieldCount = h('span');
$('#shield').append(icon('shield'), shieldCount);

// ---------- Zustand ----------
let state = { tabs: [], active: 0, bookmarked: false, shield: true, blocked_total: 0 };
let settings = {};
let view = null; // geöffnete Ebene
const current = () => state.tabs.find(t => t.id === state.active) ?? {};
const isStart = () => !current().url;

const tabEls = new Map();
function renderTabs() {
    const box = $('#tabs');
    for (const [id, el] of tabEls) {
        if (state.tabs.some(t => t.id === id)) continue;
        tabEls.delete(id);
        el.classList.add('out');
        setTimeout(() => { el.remove(); moveGlow(); }, 220);
    }
    state.tabs.forEach((t, i) => {
        let el = tabEls.get(t.id);
        if (!el) {
            el = h('div', { class: 'tab', role: 'tab' }, h('div', { class: 'fav' }), h('span'),
                h('button', { class: 'x', title: 'Schließen (Strg+W)', onclick: e => { e.stopPropagation(); host('tab_close', { id: t.id }); } }, icon('x')));
            el.addEventListener('pointerdown', e => dragTab(e, t.id, el));
            el.addEventListener('auxclick', e => { if (e.button === 1) host('tab_close', { id: t.id }); });
            tabEls.set(t.id, el);
        }
        const live = [...box.querySelectorAll('.tab:not(.out)')];
        if (live[i] !== el) box.insertBefore(el, live[i] ?? null);
        el.classList.toggle('active', t.id === state.active);
        el.title = t.title || t.url || 'Neuer Tab';
        el.children[1].textContent = t.title || hostOf(t.url || '') || 'Neuer Tab';
        const key = t.loading ? 'spin' : t.icon || 'av:' + (t.url || '');
        if (el.dataset.icon !== key) {
            el.dataset.icon = key;
            let f;
            if (t.loading) f = h('div', { class: 'fav spin' });
            else if (t.icon) f = h('img', { class: 'fav', src: t.icon, onerror: e => e.target.replaceWith(avatar(t.url, 'fav')) });
            else if (t.url) f = avatar(t.url, 'fav');
            else { f = h('div', { class: 'fav' }, icon('home')); f.style.color = 'var(--dim)'; }
            el.firstChild.replaceWith(f);
        }
    });
    moveGlow();
}
function moveGlow() {
    const el = tabEls.get(state.active);
    if (!el) return;
    $('#tabglow').style.width = el.offsetWidth + 'px';
    $('#tabglow').style.transform = `translateX(${el.offsetLeft}px)`;
}
new ResizeObserver(moveGlow).observe($('#tabs'));

function dragTab(e, id, el) {
    if (e.button !== 0 || e.target.closest('.x')) return;
    if (id !== state.active) host('tab_select', { id });
    const start = e.clientX;
    let base = 0, moved = false;
    el.setPointerCapture(e.pointerId);
    const move = ev => {
        const dx = ev.clientX - start - base;
        if (!moved && Math.abs(dx) < 6) return;
        moved = true;
        el.classList.add('drag');
        const w = el.offsetWidth + 3;
        const i = state.tabs.findIndex(t => t.id === id);
        const step = dx > w / 2 ? 1 : dx < -w / 2 ? -1 : 0;
        if (step && state.tabs[i + step]) {
            [state.tabs[i], state.tabs[i + step]] = [state.tabs[i + step], state.tabs[i]];
            base += step * w;
            renderTabs();
        }
        const off = ev.clientX - start - base;
        el.style.transform = `translateX(${off}px)`;
        $('#tabglow').style.transform = `translateX(${el.offsetLeft + off}px)`;
    };
    const up = () => {
        el.removeEventListener('pointermove', move);
        el.classList.remove('drag');
        el.style.transform = '';
        moveGlow();
        if (moved) host('tab_order', { ids: state.tabs.map(t => t.id) });
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('lostpointercapture', up, { once: true });
}

let lastBlocked = 0;
function render() {
    renderTabs();
    const t = current();
    $('#back').disabled = !t.back;
    $('#fwd').disabled = !t.fwd;
    $('#reload').disabled = !t.url;
    $('#reload').replaceChildren(icon(t.loading ? 'stop' : 'reload'));
    $('#address').classList.toggle('loading', !!t.loading);
    const text = $('#urltext');
    if (t.url) {
        const u = new URL(t.url);
        const rest = u.pathname + u.search;
        text.replaceChildren(u.protocol === 'http:' ? h('i', {}, 'Nicht sicher · ') : '', u.hostname.replace(/^www\./, ''), h('i', {}, rest === '/' ? '' : rest));
    } else text.textContent = 'Suchen oder Adresse eingeben';
    $('#star').classList.toggle('on', state.bookmarked);
    $('#star').disabled = !t.url;
    const n = t.blocked ?? 0;
    $('#shield').classList.toggle('off', !state.shield);
    $('#shield').title = state.shield ? `Werbeblocker aktiv – ${n} Anfragen auf dieser Seite blockiert` : 'Werbeblocker auf dieser Seite aus';
    shieldCount.textContent = state.shield && n ? n : '';
    if (n > lastBlocked && state.shield) { $('#shield').classList.remove('pop'); void $('#shield').offsetWidth; $('#shield').classList.add('pop'); }
    lastBlocked = n;
    document.body.classList.toggle('max', !!state.maximized);
    const start = isStart();
    if (start !== $('#ntp').classList.contains('show')) {
        $('#ntp').classList.toggle('show', start);
        if (start) startPage(); else aurora.stop();
    }
    dock();
}

// ---------- Infoleiste (Suche auf der Seite) ----------
let barKind = null;
function infobar(kind, ...kids) {
    barKind = kind;
    const open = !!kind;
    if (open) $('#infoinner').replaceChildren(...kids);
    $('#infobar').classList.toggle('open', open);
    document.documentElement.style.setProperty('--chrome', open ? '146px' : '92px');
    host('layout', { top: open ? 146 : 92 });
}
const closeBar = () => infobar(null);

// ---------- Karte über der Seite (Anmelden, Passwort speichern) ----------
/** Tab → sein Login-Formular: { url, closed, filled } */
const forms = new Map();
/** Tab → zuletzt eingesetztes Login; fragt eine Seite das Passwort erst im zweiten Schritt ab, gilt dasselbe Konto. */
const used = new Map();
let card = null; // { kind, tab, url }
let covered = false; // Eine Ebene verdeckt die Seite; dann braucht nichts zu schweben.
/** Meldet dem Host, welche Flächen über der Seite stehen bleiben sollen. */
function floats() {
    $('#card').classList.toggle('show', !!card && !covered);
    const rects = [...document.querySelectorAll('#card.show, #ctl.show, .toast')].map(e => {
        const box = e.id ? { x: 0, y: 0 } : { x: $('#toasts').offsetLeft, y: $('#toasts').offsetTop };
        return [box.x + e.offsetLeft, box.y + e.offsetTop, e.offsetWidth, e.offsetHeight];
    });
    host('float', { rects });
}
new ResizeObserver(floats).observe($('#card'));
new ResizeObserver(floats).observe($('#ctl'));
new ResizeObserver(floats).observe($('#toasts'));
addEventListener('resize', floats);
function showCard(next, title, ...kids) {
    card = next;
    $('#card').replaceChildren(h('div', { class: 'top' }, icon('key'), h('div', {}, title), ib('x', 'Schließen', () => {
        const f = forms.get(card?.tab);
        if (f) f.closed = true;
        closeCard();
    })), ...kids.flat().filter(Boolean));
    floats();
}
function closeCard() {
    card = null;
    floats();
}
const login = (name, sub, onclick) => h('button', { class: 'row', onclick }, avatar(name || '?'), h('div', { class: 'tx' }, h('div', {}, name || '(ohne Name)'), h('small', {}, sub)));

async function offerSave(data) {
    const kind = await send('vault_should_save', data);
    if (!kind) return;
    const save = async () => {
        if (!(await ensureVault())) return;
        if (await send('vault_should_save', data)) await send('vault_store', data);
        closeCard();
        toast('Im Tresor gespeichert');
    };
    const site = hostOf(data.url);
    showCard({ kind: 'save', tab: state.active, url: data.url }, kind === 'update' ? 'Passwort aktualisieren?' : 'Passwort speichern?',
        h('div', { class: 'row' }, avatar(data.url), h('div', { class: 'tx' }, h('div', {}, data.username || '(ohne Name)'), h('small', {}, site + ' · ••••••••'))),
        h('div', { class: 'acts' }, h('button', { class: 'btn', onclick: closeCard }, 'Nicht jetzt'), h('button', { class: 'btn pri', onclick: attempt(save) }, 'Speichern')));
}
let asked = 0;
/** Setzt für das Formular im aktiven Tab das passende Login ein und bietet weitere an. Liefert, ob es etwas anzubieten gab. */
async function offerFill(force) {
    const tab = state.active, f = forms.get(tab), run = ++asked;
    if (!f) { $('#key').classList.remove('hit'); return false; }
    const st = await send('vault_state');
    const logins = st.unlocked ? await send('vault_matches', { url: f.url }) : [];
    if (run !== asked || state.active !== tab || forms.get(tab) !== f) return false;
    const any = st.exists && (!st.unlocked || logins.length > 0);
    $('#key').classList.toggle('hit', any);
    if (!any) { if (card?.kind === 'fill') closeCard(); return false; }
    // Ein noch offenes „Speichern?“ für dieselbe Seite hat Vorrang.
    if (!force && (f.closed || card?.kind === 'update' || (card?.kind === 'save' && hostOf(card.url) === hostOf(f.url)))) return true;
    const pick = logins.find(l => l.auto && l.id === used.get(tab)) ?? logins.find(l => l.auto);
    if (pick && !f.filled) {
        f.filled = true;
        try { await host('fill', { id: pick.id, auto: true }); used.set(tab, pick.id); f.used = pick.id; } catch { /* Seite schon gewechselt */ }
        if (state.active !== tab || forms.get(tab) !== f) return true;
        // Gibt es nur dieses eine Konto, muss nichts mehr gefragt werden.
        if (logins.length === 1) { f.closed = true; if (card?.kind === 'fill') closeCard(); return true; }
    }
    const me = { kind: 'fill', tab, url: f.url }, title = 'Anmelden bei ' + hostOf(f.url);
    if (!st.unlocked) {
        const [box, pw] = pwField('Master-Passwort');
        const msg = h('p', { class: 'err' });
        const unlock = async () => {
            try { await send('vault_unlock', { password: pw.value }); if (!(await offerFill(true))) toast('Für diese Seite ist kein Passwort gespeichert'); } catch (e) { msg.textContent = say(e); floats(); }
        };
        pw.addEventListener('keydown', e => { if (e.key === 'Enter') unlock(); });
        showCard(me, title, h('p', {}, 'Öffne deinen Tresor, dann trägt Oxide dein Login ein.'), box, msg, h('div', { class: 'acts' }, h('button', { class: 'btn pri', onclick: unlock }, 'Tresor öffnen')));
        return true;
    }
    showCard(me, title, logins.slice(0, 6).map(l => login(l.username, hostOf(l.url) + (l.id === f.used ? ' · eingesetzt' : ' · ••••••••'), async () => {
        try {
            await host('fill', { id: l.id });
            f.closed = f.filled = true;
            used.set(tab, f.used = l.id);
            closeCard();
            host('focus_page');
        } catch (e) {
            if (e.message === 'vault_locked') offerFill(true); else toast(say(e));
        }
    })), h('div', { class: 'acts' }, h('button', { class: 'btn', onclick: () => { closeCard(); openView('vault'); } }, 'Alle Passwörter')));
    return true;
}
// ---------- Auswahllisten, Menüs und Dialoge der Seite (nur Rust-Engine) ----------
let control = null;
function hideControl(key) {
    if (!control || (key !== undefined && control.key !== key)) return;
    control = null;
    $('#ctl').classList.remove('show');
    floats();
}
function answer(value) {
    const key = control?.key;
    hideControl();
    if (key !== undefined) { host('control', { key, value }); host('focus_page'); }
}
function showControl(c) {
    if (control) answer(null);
    control = c;
    const box = $('#ctl'), [x, y, w, hgt] = c.rect;
    box.className = 'glass ' + c.kind;
    if (c.kind === 'dialog' || c.kind === 'color') {
        const input = c.form === 'prompt' || c.kind === 'color' ? h('input', { type: 'text', value: c.value || '' }) : null;
        const done = () => answer(input ? input.value : true);
        let from = ''; try { from = new URL(c.page).hostname; } catch { /* leere Seite */ }
        box.replaceChildren(h('b', {}, c.kind === 'color' ? 'Farbe als #rrggbb' : `${from || 'Diese Seite'} meldet`), h('p', {}, c.text || ''), input || '', h('div', { class: 'acts' },
            c.form === 'alert' ? '' : h('button', { class: 'btn', onclick: () => answer(null) }, 'Abbrechen'), h('button', { class: 'btn pri', onclick: done }, 'OK')));
        box.onkeydown = e => { if (e.key === 'Escape') answer(null); else if (e.key === 'Enter' && !e.target.closest('button:not(.pri)')) { e.preventDefault(); done(); } };
        host('focus_ui');
        setTimeout(() => (input || box.querySelector('.pri')).focus(), 30);
    } else {
        const picked = new Set(c.selected || []);
        box.replaceChildren(...c.items.map(i => i.group ? h('small', {}, i.label) : h('button', { disabled: i.off, class: picked.has(i.id) ? 'on' : '', onclick: e => {
            if (!c.multiple) return answer(c.kind === 'select' ? [i.id] : i.id);
            if (!picked.delete(i.id)) picked.add(i.id);
            e.currentTarget.classList.toggle('on');
        } }, i.label)), c.multiple ? h('button', { class: 'btn pri', onclick: () => answer([...picked]) }, 'Fertig') : '');
        box.style.minWidth = c.kind === 'select' ? w + 'px' : '210px';
    }
    box.classList.add('show');
    if (c.items) {
        const top = y + hgt + 4, up = top + box.offsetHeight > innerHeight - 8;
        box.style.left = Math.max(8, Math.min(x, innerWidth - box.offsetWidth - 8)) + 'px';
        box.style.top = Math.max(8, up ? y - box.offsetHeight - 4 : top) + 'px';
        box.querySelector('.on')?.scrollIntoView({ block: 'center' });
    } else box.style.left = box.style.top = '';
    floats();
}
addEventListener('mousedown', e => { if (control && control.kind !== 'dialog' && !e.target.closest('#ctl')) answer(null); }, true);

// ---------- Neue Version ----------
let later = ''; // Version, die der Nutzer gerade nicht wollte
async function lookForUpdate(asked) {
    const found = await host('update_check');
    if (!found || (!asked && found.version === later)) return found;
    // Eine Anmeldung nicht unterbrechen.
    if (!asked && (card || view)) { setTimeout(() => lookForUpdate().catch(() => {}), 30e3); return found; }
    const bar = h('i'), text = h('p', {}, found.notes || 'Deine Passwörter, Anmeldungen und Tabs bleiben erhalten.');
    const install = async () => {
        go.disabled = wait.disabled = true;
        go.textContent = 'Lädt …';
        try {
            await host('update_install');
            go.textContent = 'Startet neu …';
        } catch (e) {
            text.textContent = say(e);
            go.disabled = wait.disabled = false;
            go.textContent = 'Noch einmal';
            floats();
        }
    };
    const wait = h('button', { class: 'btn', onclick: () => { later = found.version; closeCard(); } }, 'Später');
    const go = h('button', { class: 'btn pri', onclick: install }, 'Jetzt aktualisieren');
    showCard({ kind: 'update' }, `Oxide ${found.version} ist da`, text, h('div', { class: 'meter' }, bar), h('div', { class: 'acts' }, wait, go));
    $('#card .top .ic').replaceWith(icon('down'));
    updateBar = bar;
    return found;
}
let updateBar = null;
function findBar() {
    const input = h('input', { placeholder: 'Auf der Seite suchen', onkeydown: e => {
        if (e.key === 'Enter') host('find', { text: input.value, back: e.shiftKey });
        if (e.key === 'Escape') { closeBar(); host('focus_page'); }
    }, oninput: () => host('find', { text: input.value, fresh: true }) });
    infobar('find', icon('search'), h('div', { class: 'field grow' }, input), ib('back', 'Vorheriger', () => host('find', { text: input.value, back: true })),
        ib('fwd', 'Nächster', () => host('find', { text: input.value })), ib('x', 'Schließen', closeBar));
    host('focus_ui');
    setTimeout(() => input.focus(), 30);
}

// ---------- Ebenen über der Seite ----------
const views = {};
async function openView(name, arg) {
    const first = !view;
    view = name;
    if (name !== 'vault') cancelWaiter();
    if (first && !isStart()) await host('overlay', { on: true });
    if (view !== name) return;
    $('#overlay').classList.add('open');
    const sheet = $('#sheet');
    sheet.replaceChildren();
    const panel = h('div', { class: name === 'palette' ? 'panel palette' : 'panel' });
    sheet.append(panel);
    dock();
    await attempt(() => views[name](panel, arg))();
}
function closeOverlay() {
    if (!view) return;
    view = null;
    cancelWaiter();
    $('#overlay').classList.remove('open');
    for (const p of $('#sheet').children) p.classList.add('leave');
    dock();
    setTimeout(() => {
        if (view) return;
        $('#sheet').replaceChildren();
        $('#snap').classList.remove('show');
        covered = false;
        host('overlay', { on: false });
        floats();
        offerFill();
        if (isStart()) startPage();
    }, isStart() ? 0 : 170);
}
$('#scrim').onclick = closeOverlay;
const head = (title, ...kids) => h('div', { class: 'phead' }, h('h2', {}, title), ...kids);
const rows = (list, make) => list.map((x, i) => { const r = make(x); r.classList.add('in'); r.style.setProperty('--i', i); return r; });
const empty = (ic, text) => h('div', { class: 'empty' }, icon(ic), text);
const searchField = (fn, ph = 'Suchen') => h('div', { class: 'field' }, icon('search'), h('input', { placeholder: ph, oninput: debounce(e => fn(e.target.value), 120) }));
const go = url => { closeOverlay(); host('go', { url }); };

views.palette = (panel, text) => {
    const tab = current();
    const input = h('input', { value: text ?? tab.url ?? '', placeholder: 'Suchen oder Adresse eingeben', spellcheck: false });
    const list = h('div', { class: 'pbody' });
    panel.append(h('div', { class: 'q' }, icon('search'), input), list);
    let items = [], sel = -1, run = 0;
    const paint = () => [...list.querySelectorAll('.row')].forEach((r, i) => { r.classList.toggle('sel', i === sel); if (i === sel) r.scrollIntoView({ block: 'nearest' }); });
    const submit = async v => go(await send('resolve', { input: v }));
    const show = () => {
        list.replaceChildren(...items.map((it, i) => h('button', { class: 'row', onclick: it.run, onmousemove: () => { if (sel !== i) { sel = i; paint(); } } },
            it.url ? avatar(it.url) : h('div', { class: 'av plain' }, icon('search')),
            h('div', { class: 'tx' }, h('div', {}, it.title), it.url && h('small', {}, it.url)), h('span', { class: 'pill' }, it.tag))));
        paint();
    };
    const update = async () => {
        const q = input.value.trim(), me = ++run;
        sel = -1;
        if (!q || q === tab.url) {
            const top = await send('top_sites', { limit: 6 });
            if (me !== run) return;
            items = top.map(v => ({ title: v.title || hostOf(v.url), url: v.url, tag: 'Häufig', run: () => go(v.url) }));
            return show();
        }
        const lower = q.toLowerCase();
        const tabs = state.tabs.filter(t => t.id !== state.active && t.url && (t.title + t.url).toLowerCase().includes(lower)).slice(0, 2)
            .map(t => ({ title: t.title || t.url, url: t.url, tag: 'Offener Tab', run: () => { closeOverlay(); host('tab_select', { id: t.id }); } }));
        const pages = (await send('suggest', { query: q })).map(p => ({ title: p.title || p.url, url: p.url, tag: p.kind === 'bookmark' ? 'Lesezeichen' : 'Verlauf', run: () => go(p.url) }));
        if (me !== run) return;
        const base = [{ title: q, tag: 'Öffnen', run: () => submit(q) }, ...tabs, ...pages];
        items = base;
        show();
        const remote = await send('suggest_remote', { query: q });
        if (me !== run) return;
        items = [...base, ...remote.filter(s => s !== q).map(s => ({ title: s, tag: 'Suche', run: () => submit(s) }))].slice(0, 11);
        show();
    };
    const lazy = debounce(update, 90);
    input.oninput = lazy;
    input.onkeydown = e => {
        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault();
            sel = Math.max(-1, Math.min(items.length - 1, sel + (e.key === 'ArrowDown' ? 1 : -1)));
            paint();
        } else if (e.key === 'Enter' && input.value.trim()) {
            if (sel >= 0) items[sel].run(); else submit(input.value);
        }
    };
    input.focus();
    input.select();
    update();
};

views.history = async panel => {
    const list = h('div', { class: 'pbody' });
    const load = async (query = '') => {
        const items = await send('history', { query, limit: 300 });
        let day = '';
        const out = [];
        rows(items, v => h('div', { class: 'row', onclick: () => go(v.url) }, avatar(v.url),
            h('div', { class: 'tx' }, h('div', {}, v.title || v.url), h('small', {}, v.url)), h('time', {}, when(v.last)),
            ib('x', 'Entfernen', async e => { e.stopPropagation(); const r = e.currentTarget.closest('.row'); await send('history_delete', { url: v.url }); r.remove(); })))
            .forEach((r, i) => {
                const d = new Date(items[i].last).toLocaleDateString('de', { weekday: 'long', day: 'numeric', month: 'long' });
                if (d !== day) out.push(h('h3', {}, day = d));
                out.push(r);
            });
        list.replaceChildren(...(out.length ? out : [empty('clock', query ? 'Nichts gefunden' : 'Dein Verlauf ist leer')]));
    };
    const clear = async () => { await send('history_delete'); toast('Verlauf gelöscht'); load(); };
    panel.append(head('Verlauf', searchField(load), confirmButton('Leeren', clear)), list);
    await load();
};
const confirmButton = (label, fn) => {
    let armed = false;
    return h('button', { class: 'btn bad', onclick: e => {
        const b = e.currentTarget;
        if (armed) { armed = false; b.textContent = label; return fn(); }
        armed = true;
        b.textContent = 'Wirklich?';
        setTimeout(() => { armed = false; b.textContent = label; }, 3000);
    } }, label);
};

views.bookmarks = async panel => {
    const list = h('div', { class: 'pbody' });
    const load = async (query = '') => {
        const items = await send('bookmarks', { query });
        let folder = '';
        const out = [];
        rows(items, b => h('div', { class: 'row', onclick: () => go(b.url) }, avatar(b.url), h('div', { class: 'tx' }, h('div', {}, b.title || hostOf(b.url)), h('small', {}, b.url)),
            ib('trash', 'Löschen', async e => { e.stopPropagation(); const r = e.currentTarget.closest('.row'); await send('bookmark_toggle', { url: b.url }); r.remove(); })))
            .forEach((r, i) => { if (items[i].folder !== folder) out.push(h('h3', {}, folder = items[i].folder)); out.push(r); });
        list.replaceChildren(...(out.length ? out : [empty('book', query ? 'Nichts gefunden' : 'Noch keine Lesezeichen. Mit dem Stern in der Adressleiste legst du welche an.')]));
    };
    panel.append(head('Lesezeichen', searchField(load)), list);
    await load();
};

views.downloads = async panel => {
    const items = await host('downloads');
    panel.append(head('Downloads', h('button', { class: 'btn', onclick: () => host('open_downloads') }, 'Ordner öffnen')), h('div', { class: 'pbody' },
        items.length ? rows(items, d => h('div', { class: 'row' }, h('div', { class: 'av plain' }, icon('file')), h('div', { class: 'tx' }, h('div', {}, d.name), h('small', {}, hostOf(d.url))),
            h('span', { class: 'pill' + (d.state === 'failed' ? ' bad' : '') }, { active: 'Lädt …', done: 'Fertig', failed: 'Fehlgeschlagen' }[d.state]))) : empty('down', 'Noch keine Downloads in dieser Sitzung')));
};

// ---------- Tresor ----------
let vaultWaiter = null;
const cancelWaiter = () => { vaultWaiter?.(false); vaultWaiter = null; };
/** Öffnet bei Bedarf den Tresor-Dialog und wartet auf das Entsperren. */
async function ensureVault() {
    if ((await send('vault_state')).unlocked) return true;
    vaultWaiter?.(false);
    return new Promise(done => { vaultWaiter = done; openView('vault'); });
}
const pwField = (ph, props = {}) => {
    const input = h('input', { type: 'password', placeholder: ph, autocomplete: 'off', ...props });
    return [h('div', { class: 'field' }, icon('lock'), input, ib('eye', 'Anzeigen', () => { input.type = input.type === 'password' ? 'text' : 'password'; })), input];
};
const meter = input => {
    const bar = h('i');
    const update = debounce(async () => {
        const s = input.value ? await send('password_strength', { password: input.value }) : -1;
        bar.style.width = (s + 1) * 20 + '%';
        bar.style.background = ['#ff5d73', '#ff5d73', '#ffb14e', '#b5e34f', '#4fe3a5'][s] ?? 'transparent';
    }, 80);
    input.addEventListener('input', update);
    update();
    return h('div', { class: 'meter' }, bar);
};
views.vault = async panel => {
    const st = await send('vault_state');
    if (!st.unlocked) return vaultGate(panel, st.exists);
    if (vaultWaiter) { const w = vaultWaiter; vaultWaiter = null; w(true); }
    const list = h('div', { class: 'pbody' });
    let all = [], audit = new Map();
    const paint = (q = '') => {
        const hit = all.filter(l => (l.url + l.username + l.title).toLowerCase().includes(q.toLowerCase()));
        list.replaceChildren(...(hit.length ? rows(hit, l => {
            const a = audit.get(l.id);
            return h('div', { class: 'row', onclick: () => edit(l.id) }, avatar(l.url || l.title), h('div', { class: 'tx' }, h('div', {}, hostOf(l.url) || l.title), h('small', {}, l.username || '(ohne Benutzername)')),
                a?.weak && h('span', { class: 'pill bad' }, 'Schwach'), a?.reused && h('span', { class: 'pill bad' }, 'Mehrfach'),
                ib('copy', 'Passwort kopieren', attempt(async e => { e.stopPropagation(); await host('copy_secret', { id: l.id }); toast('Kopiert – wird in 30 s aus der Zwischenablage gelöscht'); })));
        }) : [empty('key', q ? 'Nichts gefunden' : 'Noch keine Passwörter. Importiere sie aus deinem alten Browser oder lege eins an.')]),
            q ? '' : h('div', { class: 'row', onclick: change }, h('div', { class: 'av plain' }, icon('lock')), h('div', { class: 'tx' }, h('div', {}, 'Master-Passwort ändern'))));
    };
    const change = () => {
        const [oldBox, old] = pwField('Bisheriges Master-Passwort'), [box, pw] = pwField('Neues Master-Passwort'), [box2, pw2] = pwField('Neues Master-Passwort wiederholen');
        panel.replaceChildren(head('Master-Passwort ändern'), h('div', { class: 'form' }, oldBox, box, meter(pw), box2, h('div', { class: 'acts' }, h('div', { class: 'spacer' }),
            h('button', { class: 'btn', onclick: () => openView('vault') }, 'Abbrechen'),
            h('button', { class: 'btn pri', onclick: attempt(async () => {
                if (pw.value !== pw2.value) return toast('Die neuen Passwörter stimmen nicht überein');
                await send('vault_change', { old: old.value, new: pw.value });
                toast('Master-Passwort geändert');
                openView('vault');
            }) }, 'Ändern'))));
        old.focus();
    };
    const edit = async id => {
        const l = id ? await send('vault_get', { id }) : { url: '', username: '', password: await send('password_generate', {}), title: '', note: '' };
        const f = (k, ph) => h('div', { class: 'field' }, h('input', { placeholder: ph, value: l[k], oninput: e => { l[k] = e.target.value; } }));
        const [box, pw] = pwField('Passwort', { value: l.password });
        pw.addEventListener('input', () => { l.password = pw.value; });
        box.append(ib('dice', 'Sicheres Passwort erzeugen', async () => { pw.value = l.password = await send('password_generate', {}); pw.type = 'text'; pw.dispatchEvent(new Event('input')); }));
        panel.replaceChildren(head(id ? 'Login bearbeiten' : 'Neues Login'), h('div', { class: 'form' }, f('url', 'Adresse, z. B. https://beispiel.de'), f('username', 'Benutzername oder E-Mail'), box, meter(pw), f('note', 'Notiz'),
            h('div', { class: 'acts' }, id && confirmButton('Löschen', async () => { await send('vault_delete', { id }); openView('vault'); }), h('div', { class: 'spacer' }),
                h('button', { class: 'btn', onclick: () => openView('vault') }, 'Abbrechen'),
                h('button', { class: 'btn pri', onclick: attempt(async () => {
                    if (l.url && !l.url.includes('://')) l.url = 'https://' + l.url;
                    await send('vault_save', { login: l });
                    openView('vault');
                }) }, 'Speichern'))));
    };
    panel.append(head('Passwörter', searchField(paint), ib('lock', 'Tresor sperren', async () => { await send('vault_lock'); openView('vault'); }), h('button', { class: 'btn pri', onclick: () => edit() }, 'Neu')), list);
    all = await send('vault_list');
    paint();
    audit = new Map((await send('vault_audit')).map(a => [a.id, a]));
    if (audit.size) paint(panel.querySelector('.phead input')?.value);
};
function vaultGate(panel, exists) {
    const [box, pw] = pwField('Master-Passwort');
    const [box2, pw2] = pwField('Master-Passwort wiederholen');
    const msg = h('p', { class: 'err' });
    const fail = t => { msg.textContent = t; panel.classList.remove('shake'); void panel.offsetWidth; panel.classList.add('shake'); };
    const ok = async () => {
        if (!exists && pw.value !== pw2.value) return fail('Die Passwörter stimmen nicht überein');
        button.disabled = true;
        try {
            await send(exists ? 'vault_unlock' : 'vault_create', { password: pw.value });
            const w = vaultWaiter;
            vaultWaiter = null;
            if (w) { closeOverlay(); w(true); } else openView('vault');
        } catch (e) { fail(say(e)); }
        button.disabled = false;
    };
    const button = h('button', { class: 'btn pri', onclick: ok }, exists ? 'Entsperren' : 'Tresor anlegen');
    panel.append(head(exists ? 'Tresor entsperren' : 'Passwort-Tresor einrichten'), h('div', { class: 'form' },
        !exists && h('p', {}, 'Deine Passwörter werden nur auf diesem Gerät gespeichert und mit deinem Master-Passwort verschlüsselt (Argon2id + XChaCha20-Poly1305). Es lässt sich nicht zurücksetzen – merk es dir gut.'),
        box, !exists && meter(pw), !exists && box2, msg, h('div', { class: 'acts' }, button)));
    panel.onkeydown = e => { if (e.key === 'Enter' && e.target.tagName === 'INPUT') ok(); };
    pw.focus();
}

// ---------- Import ----------
views.import = async panel => {
    const done = r => toast(`Importiert: ${r.passwords} Passwörter, ${r.history} Verlaufseinträge, ${r.bookmarks} Lesezeichen`);
    const file = async () => {
        const picked = await host('import_pick');
        if (!picked) return;
        try { done(await host('import_run')); } catch (e) {
            if (!/^vault_/.test(e.message)) throw e;
            if (!(await ensureVault())) return;
            done(await host('import_run'));
        }
        openView('vault');
    };
    const profiles = await send('import_detect');
    panel.append(head('Aus anderem Browser übernehmen'), h('div', { class: 'pbody' },
        profiles.length ? h('h3', {}, 'Auf diesem PC gefunden – Verlauf und Lesezeichen') : null,
        rows(profiles, p => h('div', { class: 'row' }, avatar(p.browser), h('div', { class: 'tx' }, h('div', {}, p.browser), h('small', {}, p.profile)),
            h('button', { class: 'btn pri', onclick: async e => {
                const b = e.currentTarget;
                b.disabled = true;
                b.textContent = 'Importiere …';
                try { done(await send('import_profile', { path: p.path })); b.textContent = 'Fertig ✓'; } catch (x) { toast(say(x)); b.textContent = 'Übernehmen'; b.disabled = false; }
            } }, 'Übernehmen'))),
        h('h3', {}, 'Passwörter und Dateien'),
        h('div', { class: 'row' }, h('div', { class: 'av plain' }, icon('file')), h('div', { class: 'tx' }, h('div', {}, 'Datei importieren'), h('small', {}, 'Passwort-CSV, Lesezeichen-HTML, Google-Takeout (ZIP/JSON), places.sqlite')),
            h('button', { class: 'btn pri', onclick: attempt(file) }, 'Auswählen')),
        h('div', { class: 'form' }, h('p', {}, 'Passwörter gibt jeder Browser nur nach Bestätigung als CSV heraus: Chrome, Edge, Brave, Opera und Vivaldi unter Einstellungen → Passwörter → Exportieren, Firefox unter about:logins → ⋯ → Passwörter exportieren. Lösche die CSV-Datei nach dem Import – sie ist unverschlüsselt.'))));
};

// ---------- Einstellungen ----------
views.settings = async panel => {
    const [engines, info, stats] = await Promise.all([send('engines'), send('filters_info'), host('about')]);
    const set = async (key, value) => { settings[key] = value; await send('set', { key, value }); applyTheme(); };
    const toggle = (key, def, title, sub) => {
        const on = () => settings[key] ?? def;
        const sw = h('button', { class: 'switch' + (on() ? ' on' : ''), role: 'switch', onclick: () => { set(key, !on()); sw.classList.toggle('on', on()); } });
        return h('div', { class: 'row' }, h('div', { class: 'tx' }, h('div', {}, title), h('small', {}, sub)), sw);
    };
    const choose = (key, def, title, sub, options) => h('div', { class: 'row' }, h('div', { class: 'tx' }, h('div', {}, title), h('small', {}, sub)),
        h('select', { onchange: e => set(key, e.target.value) }, options.map(([v, n]) => h('option', { value: v, selected: (settings[key] ?? def) === v }, n))));
    const age = h('small', {}, info.updated ? 'Stand: ' + new Date(info.updated).toLocaleString('de') : 'Mitgelieferter Stand');
    panel.append(head('Einstellungen'), h('div', { class: 'pbody' },
        h('h3', {}, 'Allgemein'),
        choose('engine', 'duckduckgo', 'Suchmaschine', 'Für Eingaben in der Adressleiste', engines.map(e => [e.id, e.name])),
        choose('theme', 'dark', 'Aussehen', 'Hell, dunkel oder wie Windows', [['dark', 'Dunkel'], ['light', 'Hell'], ['auto', 'System']]),
        toggle('restore', true, 'Tabs wiederherstellen', 'Beim Start dort weitermachen, wo du aufgehört hast'),
        toggle('suggestions', true, 'Suchvorschläge', 'Sendet Eingaben beim Tippen an die Suchmaschine'),
        h('h3', {}, 'Schutz'),
        toggle('adblock', true, 'Werbung und Tracker blockieren', `${stats.blocked_total.toLocaleString('de')} Anfragen bisher blockiert`),
        toggle('popups', true, 'Pop-ups blockieren', 'Fenster, die ohne Klick aufgehen, werden verworfen'),
        h('div', { class: 'row' }, h('div', { class: 'tx' }, h('div', {}, `${info.lists.length} Filterlisten`), age),
            h('button', { class: 'btn', title: info.lists.join('\n'), onclick: async e => {
                const b = e.currentTarget;
                b.disabled = true; b.textContent = 'Lädt …';
                try { const n = await send('filters_update'); age.textContent = 'Stand: ' + new Date(n.updated).toLocaleString('de'); toast('Filterlisten sind aktuell'); } catch (x) { toast(say(x)); }
                b.disabled = false; b.textContent = 'Aktualisieren';
            } }, 'Aktualisieren')),
        h('div', { class: 'row' }, h('div', { class: 'tx' }, h('div', {}, 'Browserdaten löschen'), h('small', {}, 'Cookies, Cache und angemeldete Sitzungen aller Seiten')), confirmButton('Löschen', async () => { await host('clear_data'); toast('Browserdaten gelöscht'); })),
        h('div', { class: 'row' }, h('div', { class: 'tx' }, h('div', {}, `Oxide ${stats.version}`), h('small', {}, 'Sucht beim Start und alle drei Stunden nach neuen Versionen')),
            h('button', { class: 'btn', onclick: attempt(async () => {
                if (await lookForUpdate(true)) closeOverlay(); else toast('Du hast die neueste Version');
            }) }, 'Nach Update suchen')),
        h('div', { class: 'form' }, h('p', {}, `Werbeblocker: Braves adblock-rust mit uBlock-Origin-Regeln`))));
};
views.shield = panel => {
    const t = current(), site = hostOf(t.url || '');
    const text = h('small');
    const sw = h('button', { class: 'switch', role: 'switch', onclick: async () => { state.shield = await send('shield_site', { url: t.url, on: !state.shield }); paint(); host('reload'); } });
    const paint = () => { sw.classList.toggle('on', state.shield); text.textContent = state.shield ? `${t.blocked ?? 0} Anfragen auf dieser Seite blockiert` : 'Auf dieser Seite ausgeschaltet'; };
    paint();
    panel.append(head('Werbeblocker'), h('div', { class: 'pbody' }, t.url && h('div', { class: 'row' }, avatar(t.url), h('div', { class: 'tx' }, h('div', {}, site), text), sw),
        h('div', { class: 'row', onclick: () => openView('settings') }, h('div', { class: 'av plain' }, icon('gear')), h('div', { class: 'tx' }, h('div', {}, 'Filterlisten und Einstellungen')))));
};

// ---------- Dock ----------
const dockItems = [['start', 'home', 'Start'], ['history', 'clock', 'Verlauf'], ['bookmarks', 'book', 'Lesezeichen'], ['vault', 'key', 'Passwörter'], ['import', 'imp', 'Import'], ['downloads', 'down', 'Downloads'], ['settings', 'gear', 'Einstellungen']];
const dockBtns = dockItems.map(([id, ic, label]) => h('button', { title: label, 'data-id': id }, icon(ic), h('span', {}, label)));
$('#dock').append(...dockBtns);
const pickDock = id => {
    if (id !== 'start') return openView(id);
    if (!isStart()) host('tab_new', {});
    closeOverlay();
};
function glowTo(btn) {
    $('#dockglow').style.width = btn.offsetWidth + 'px';
    $('#dockglow').style.transform = `translateX(${btn.offsetLeft}px)`;
}
function dock() {
    const shown = view ? !['palette', 'shield'].includes(view) : isStart();
    $('#dock').classList.toggle('show', shown);
    const active = view ?? 'start';
    dockBtns.forEach(b => b.classList.toggle('on', b.dataset.id === active));
    const b = dockBtns.find(x => x.classList.contains('on'));
    if (b) glowTo(b);
}
new ResizeObserver(() => { const b = dockBtns.find(x => x.classList.contains('on')); if (b) glowTo(b); }).observe($('#dock'));
// Die Leuchtfläche lässt sich über die Leiste ziehen; beim Loslassen öffnet sich das Ziel.
$('#dock').addEventListener('pointerdown', e => {
    const box = $('#dock');
    const under = ev => dockBtns.reduce((a, b) => {
        const d = x => { const r = x.getBoundingClientRect(); return Math.abs(ev.clientX - r.left - r.width / 2); };
        return d(b) < d(a) ? b : a;
    });
    box.setPointerCapture(e.pointerId);
    const move = ev => { const t = under(ev); dockBtns.forEach(b => b.classList.toggle('on', b === t)); glowTo(t); };
    box.addEventListener('pointermove', move);
    box.addEventListener('pointerup', ev => { box.removeEventListener('pointermove', move); pickDock(under(ev).dataset.id); }, { once: true });
});
// Lupeneffekt wie bei einem physischen Dock.
$('#dock').addEventListener('mousemove', e => dockBtns.forEach(b => {
    const r = b.getBoundingClientRect(), d = Math.abs(e.clientX - r.left - r.width / 2);
    b.style.transform = `scale(${1 + 0.16 * Math.max(0, 1 - d / 90)})`;
}));
$('#dock').addEventListener('mouseleave', () => dockBtns.forEach(b => { b.style.transform = ''; }));

// ---------- Startseite ----------
const aurora = (() => {
    const c = $('#aurora'), g = c.getContext('2d');
    const blobs = [['#ff6a5b', .2, .3, .55, 0], ['#a24bff', .8, .25, .6, 2], ['#3b5bff', .65, .85, .55, 4], ['#ff9a5a', .25, .9, .45, 1], ['#16c7b0', .95, .7, .35, 3]];
    let run = false, mx = .5, my = .5, px = .5, py = .5;
    addEventListener('mousemove', e => { mx = e.clientX / innerWidth; my = e.clientY / innerHeight; });
    const frame = ms => {
        if (!run) return;
        const t = ms / 1000;
        px += (mx - px) * .04; py += (my - py) * .04;
        g.clearRect(0, 0, 96, 60);
        g.globalAlpha = document.documentElement.classList.contains('light') ? .38 : .62;
        blobs.forEach(([col, x, y, r, o], i) => {
            const cx = (x + Math.sin(t * .23 + o) * .13 + (px - .5) * .09 * (i + 1) / 2) * 96;
            const cy = (y + Math.cos(t * .19 + o * 1.7) * .15 + (py - .5) * .09 * (i + 1) / 2) * 60;
            const rad = r * 52 * (1 + .12 * Math.sin(t * .31 + o));
            const f = g.createRadialGradient(cx, cy, 0, cx, cy, rad);
            f.addColorStop(0, col); f.addColorStop(1, col + '00');
            g.fillStyle = f;
            g.fillRect(0, 0, 96, 60);
        });
        requestAnimationFrame(frame);
    };
    c.width = 96; c.height = 60; // klein rendern, der CSS-Blur glättet ohnehin
    return { start() { if (!run) { run = true; requestAnimationFrame(frame); } }, stop() { run = false; } };
})();
async function startPage() {
    aurora.start();
    const sites = await send('top_sites', { limit: 8 });
    const total = state.blocked_total ?? 0;
    const hour = new Date().getHours();
    const tilt = e => {
        const r = e.currentTarget.getBoundingClientRect();
        e.currentTarget.style.setProperty('--ry', ((e.clientX - r.left) / r.width - .5) * 34 + 'deg');
        e.currentTarget.style.setProperty('--rx', (.5 - (e.clientY - r.top) / r.height) * 34 + 'deg');
    };
    $('#ntpbody').replaceChildren(h('div', { id: 'clock' }), h('div', { id: 'greet' }, hour < 5 ? 'Gute Nacht' : hour < 11 ? 'Guten Morgen' : hour < 18 ? 'Guten Tag' : 'Guten Abend'),
        h('div', { id: 'ntpsearch', class: 'glass', onclick: () => openView('palette', '') }, icon('search'), 'Suchen oder Adresse eingeben'),
        sites.length ? h('div', { id: 'dials' }, sites.map((s, i) => h('button', { class: 'dial', style: { '--i': i }, title: s.url, onmousemove: tilt, onclick: () => go(s.url) }, avatar(s.url, 'tile'), h('span', {}, hostOf(s.url))))) : h('button', { class: 'btn', onclick: () => openView('import') }, 'Daten aus anderem Browser übernehmen'),
        total ? h('div', { id: 'blockstat' }, icon('shield'), h('span', {}, h('b', {}, total.toLocaleString('de')), ' Werbe- und Trackinganfragen blockiert')) : '');
    tickClock();
}
function tickClock() {
    const c = $('#clock');
    if (!c) return;
    const text = new Date().toLocaleTimeString('de', { hour: '2-digit', minute: '2-digit' });
    [...text].forEach((ch, i) => {
        const old = c.children[i];
        if (old?.textContent === ch) return;
        const s = h('span', { class: 'flip' }, ch);
        if (old) old.replaceWith(s); else c.append(s);
    });
}
setInterval(tickClock, 1000);

// ---------- Bedienung ----------
const toggleStar = attempt(async () => {
    const t = current();
    if (!t.url) return;
    state.bookmarked = await send('bookmark_toggle', { url: t.url, title: t.title || '' });
    toast(state.bookmarked ? 'Lesezeichen gespeichert' : 'Lesezeichen entfernt');
    render();
});
const toggleView = name => (view === name ? closeOverlay() : openView(name));
const actions = {
    new_tab: () => host('tab_new', {}), close_tab: () => host('tab_close', { id: state.active }), reopen: () => host('tab_reopen'),
    next_tab: () => cycle(1), prev_tab: () => cycle(-1), address: () => openView('palette'), find: findBar, star: toggleStar,
    history: () => toggleView('history'), bookmarks: () => toggleView('bookmarks'), downloads: () => toggleView('downloads'), vault: () => toggleView('vault'),
    reload: () => host('reload'), back: () => host('back'), forward: () => host('forward'), print: () => host('print'), fullscreen: () => host('fullscreen'),
    zoom_in: () => host('zoom', { step: 1 }), zoom_out: () => host('zoom', { step: -1 }), zoom_reset: () => host('zoom', { step: 0 }),
    escape: () => { if (view) closeOverlay(); else if (card) closeCard(); else if (barKind) closeBar(); else if (current().loading) host('stop'); },
};
const cycle = d => {
    const i = state.tabs.findIndex(t => t.id === state.active);
    host('tab_select', { id: state.tabs[(i + d + state.tabs.length) % state.tabs.length].id });
};
const keymap = e => {
    const k = e.key.toLowerCase();
    if (e.key === 'Escape') return 'escape';
    if (e.key === 'F11') return 'fullscreen';
    if (e.key === 'F5') return 'reload';
    if (e.altKey && k === 'arrowleft') return 'back';
    if (e.altKey && k === 'arrowright') return 'forward';
    if (!e.ctrlKey || e.altKey) return null;
    if (e.key === 'Tab') return e.shiftKey ? 'prev_tab' : 'next_tab';
    if (e.shiftKey && k === 't') return 'reopen';
    if (e.shiftKey && k === 'o') return 'bookmarks';
    return { t: 'new_tab', w: 'close_tab', l: 'address', k: 'address', f: 'find', d: 'star', h: 'history', j: 'downloads', r: 'reload', p: 'print', '+': 'zoom_in', '=': 'zoom_in', '-': 'zoom_out', 0: 'zoom_reset' }[k];
};
let early = '';
addEventListener('keydown', e => {
    const a = keymap(e);
    // Auf der Startseite einfach lostippen.
    if (!a && !view && !barKind && isStart() && e.key.length === 1 && e.key.trim() && !e.ctrlKey && !e.altKey && !e.metaKey && !e.target.closest('input, textarea')) {
        early += e.key;
        e.preventDefault();
        if (early.length === 1) {
            openView('palette', early).then(() => {
                const input = $('#sheet input');
                if (input && early.length > 1) { input.value = early; input.dispatchEvent(new Event('input')); }
                input?.setSelectionRange(input.value.length, input.value.length);
                early = '';
            });
        }
        return;
    }
    if (!a) return;
    e.preventDefault();
    actions[a]();
});
addEventListener('contextmenu', e => { if (!e.target.closest('input')) e.preventDefault(); });
$('#newtab').onclick = actions.new_tab;
$('#back').onclick = actions.back;
$('#fwd').onclick = actions.forward;
$('#reload').onclick = () => host(current().loading ? 'stop' : 'reload');
$('#urltext').onclick = () => openView('palette');
$('#star').onclick = toggleStar;
$('#shield').onclick = () => toggleView('shield');
$('#dl').onclick = actions.downloads;
$('#key').onclick = async () => {
    if (card?.kind === 'fill') return closeCard();
    if (view || !(await offerFill(true))) actions.vault();
};
$('#menu').onclick = () => toggleView('settings');
document.querySelectorAll('[data-host]').forEach(b => { b.onclick = () => host(b.dataset.host); });

// Fenster ziehen und an den Rändern skalieren (rahmenloses Fenster).
const edge = e => {
    if (state.maximized) return '';
    const m = 6;
    return (e.clientY < m ? 'n' : e.clientY > innerHeight - m ? 's' : '') + (e.clientX < m ? 'w' : e.clientX > innerWidth - m ? 'e' : '');
};
addEventListener('mousemove', e => {
    const d = edge(e);
    document.documentElement.style.cursor = d ? d + '-resize' : '';
});
addEventListener('mousedown', e => {
    if (e.button !== 0) return;
    const d = edge(e);
    if (d) { e.preventDefault(); e.stopPropagation(); return host('win_resize', { dir: d }); }
    if (e.target.hasAttribute?.('data-drag')) { if (e.detail === 2) host('win_max'); else host('win_drag'); }
}, true);

// ---------- Ereignisse vom Host ----------
const light = matchMedia('(prefers-color-scheme: light)');
function applyTheme() {
    const t = settings.theme ?? 'dark';
    const on = t === 'light' || (t === 'auto' && light.matches);
    document.documentElement.classList.toggle('light', on);
}
light.onchange = applyTheme;
let first = true;
let touch = () => {};
window.__event = async (type, data) => {
    touch();
    if (type === 'state') {
        const other = data.active !== state.active;
        const switched = other || (data.tabs.find(t => t.id === data.active)?.url !== current().url);
        state = data;
        if (other && control) answer(null);
        if (switched && barKind) closeBar();
        if (switched && view && !first) closeOverlay();
        render();
        first = false;
        for (const id of forms.keys()) if (!data.tabs.some(t => t.id === id)) { forms.delete(id); used.delete(id); }
        if (other) {
            if (card?.kind === 'fill') closeCard();
            offerFill();
        }
    } else if (type === 'snapshot') {
        const img = $('#snap');
        if (data) {
            img.src = data;
            await img.decode().catch(() => {});
            img.classList.add('show');
        }
        covered = true;
        floats();
        host('overlay_ready');
    } else if (type === 'key') actions[data]?.();
    else if (type === 'document') {
        // Neues Dokument: Das Formular von eben gibt es nicht mehr. „Speichern?“ bleibt dagegen stehen.
        forms.delete(data.tab);
        if (card?.kind === 'fill' && card.tab === data.tab) closeCard();
        if (data.tab === state.active) $('#key').classList.remove('hit');
    } else if (type === 'login_form') {
        const f = forms.get(data.tab);
        if (!f) forms.set(data.tab, { url: data.url });
        else if (!data.field) Object.assign(f, { url: data.url, closed: false, filled: false });
        else if (!f.filled) f.closed = false;
        if (data.tab === state.active && !view && !(data.field && card)) offerFill();
    }
    else if (type === 'login_submit') offerSave(data);
    else if (type === 'update_progress') updateBar?.style.setProperty('width', data + '%');
    else if (type === 'toast') toast(data);
    else if (type === 'control') showControl(data);
    else if (type === 'control_hide') hideControl(data);
    else if (type === 'downloads' && view === 'downloads') openView('downloads');
};
(async () => {
    settings = await send('settings');
    applyTheme();
    await host('ready');
    setTimeout(() => send('filters_update', { max_age_hours: 24 }).catch(() => {}), 8000);
    // Ohne Netz einfach beim nächsten Mal.
    const look = () => lookForUpdate().catch(() => {});
    setTimeout(look, 4000);
    setInterval(look, 3 * 3600e3);
    // Tresor nach einer Viertelstunde ohne Bedienung sperren; auch Surfen zählt als Bedienung.
    let idle;
    touch = () => { clearTimeout(idle); idle = setTimeout(() => send('vault_lock'), 15 * 60e3); };
    ['mousemove', 'keydown'].forEach(n => addEventListener(n, touch));
    touch();
})();
