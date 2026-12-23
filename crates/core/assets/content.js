// Läuft vor allen Seitenskripten in jedem Frame. `__oxq` (optional) stellt der Host bereit:
// __oxq(klassen, ids, ausnahmen, callback) liefert CSS für generische Filterregeln.
const cfg = __CONFIG__;
const doc = document;
const sheet = new CSSStyleSheet();
const attach = () => {
    // adoptedStyleSheets unterliegt im Gegensatz zu <style> nicht der CSP der Seite.
    if (!doc.adoptedStyleSheets.includes(sheet)) doc.adoptedStyleSheets = [...doc.adoptedStyleSheets, sheet];
};
const addCss = css => {
    if (!css) return;
    // In einer Ebene schlägt !important jedes !important aus den Stylesheets der Seite.
    sheet.insertRule(`@layer ox{${css}}`, sheet.cssRules.length);
    attach();
};
addCss(cfg.css);

// --- Prozedurale Filter -------------------------------------------------------------------
const toMatcher = arg => {
    const m = /^\/(.+)\/([a-z]*)$/s.exec(arg);
    if (m) {
        const re = new RegExp(m[1], m[2].replace('g', ''));
        return s => re.test(s);
    }
    return s => s.includes(arg);
};
const exact = arg => (/^\/.+\/[a-z]*$/s.test(arg) ? toMatcher(arg) : s => s === arg);
const unquote = s => s.replace(/^(["'])(.*)\1$/s, '$2');
const cssOp = pseudo => arg => {
    const i = arg.indexOf(':');
    const prop = arg.slice(0, i).trim();
    const test = exact(arg.slice(i + 1).trim());
    return els => els.filter(e => test(getComputedStyle(e, pseudo).getPropertyValue(prop)));
};
const ops = {
    'css-selector': arg => (els, first) => {
        if (first) return [...doc.querySelectorAll(arg)];
        // Relative Selektoren (" > a", " b", ":not(x)") beziehen sich auf die bisherigen Treffer.
        const out = new Set();
        for (const e of els) {
            if (/^\s*[>+~]/.test(arg)) {
                const parent = e.parentElement ?? e;
                e.setAttribute('data-ox-s', '');
                parent.querySelectorAll(`[data-ox-s]${arg}`).forEach(x => out.add(x));
                e.removeAttribute('data-ox-s');
            } else if (/^\s/.test(arg)) {
                e.querySelectorAll(arg.trim()).forEach(x => out.add(x));
            } else if (e.matches(arg)) {
                out.add(e);
            }
        }
        return [...out];
    },
    'has-text': arg => { const t = toMatcher(arg); return els => els.filter(e => t(e.textContent)); },
    'min-text-length': arg => els => els.filter(e => e.textContent.length >= +arg),
    'matches-css': cssOp(null),
    'matches-css-before': cssOp('::before'),
    'matches-css-after': cssOp('::after'),
    'matches-path': arg => { const t = toMatcher(arg); return els => (t(location.pathname + location.search) ? els : []); },
    'matches-attr': arg => {
        const m = /^("[^"]*"|\/.*?\/|[^=]+)(?:=(.*))?$/s.exec(arg);
        const name = exact(unquote(m[1]));
        const value = m[2] === undefined ? () => true : exact(unquote(m[2]));
        return els => els.filter(e => [...e.attributes].some(a => name(a.name) && value(a.value)));
    },
    'upward': arg => els => els.map(e => {
        if (!/^\d+$/.test(arg)) return e.parentElement?.closest(arg);
        let n = +arg;
        while (n-- > 0 && e) e = e.parentElement;
        return e;
    }).filter(Boolean),
    'xpath': arg => (els, first) => (first ? [doc] : els).flatMap(e => {
        const r = doc.evaluate(arg, e, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
        return Array.from({ length: r.snapshotLength }, (_, i) => r.snapshotItem(i)).filter(n => n.nodeType === 1);
    }),
};
const act = (e, a) => {
    if (!a) e.style.setProperty('display', 'none', 'important');
    else if (a.type === 'remove') e.remove();
    else if (a.type === 'remove-attr') e.removeAttribute(a.arg);
    else if (a.type === 'remove-class') e.classList.remove(a.arg);
    else if (a.type === 'style') {
        for (const d of a.arg.split(';')) {
            const i = d.indexOf(':');
            if (i > 0) e.style.setProperty(d.slice(0, i).trim(), d.slice(i + 1).replace('!important', '').trim(), 'important');
        }
    }
};
const rules = [];
for (const f of cfg.procedural) {
    try {
        rules.push({ steps: f.selector.map(o => ops[o.type](o.arg)), action: f.action });
    } catch { /* ungültige Regel überspringen */ }
}
const runProcedural = () => {
    for (const r of rules) {
        try {
            let els = null;
            r.steps.forEach((step, i) => {
                els = step(els ?? [...doc.querySelectorAll('*')], i === 0);
            });
            els.forEach(e => act(e, r.action));
        } catch { /* Seite im Umbau, nächster Durchlauf */ }
    }
};

// --- Generische Regeln nach Klassen/IDs -------------------------------------------------------
const seenC = new Set(), seenI = new Set();
let newC = [], newI = [];
const collect = e => {
    if (e.id && !seenI.has(e.id)) { seenI.add(e.id); newI.push(String(e.id)); }
    for (const c of e.classList ?? []) if (!seenC.has(c)) { seenC.add(c); newC.push(c); }
};
const useGeneric = cfg.generic && typeof __oxq === 'function';
const flush = () => {
    if (!useGeneric || (!newC.length && !newI.length)) return;
    const c = newC, i = newI;
    newC = []; newI = [];
    __oxq(c, i, cfg.exceptions, addCss);
};

let queued = false, pause = 60;
const tick = () => {
    queued = false;
    attach();
    flush();
    if (!rules.length) return;
    const start = performance.now();
    runProcedural();
    // Teure Regeln auf unruhigen Seiten dürfen höchstens etwa ein Zehntel der Zeit kosten.
    pause = Math.min(2000, Math.max(60, 10 * (performance.now() - start)));
};
const schedule = () => {
    if (queued) return;
    queued = true;
    setTimeout(tick, pause);
};
if (useGeneric || rules.length || cfg.css) {
    new MutationObserver(list => {
        if (useGeneric) {
            for (const m of list) {
                if (m.type === 'attributes') { collect(m.target); continue; }
                for (const n of m.addedNodes) {
                    if (n.nodeType !== 1) continue;
                    collect(n);
                    n.querySelectorAll('[id],[class]').forEach(collect);
                }
            }
        }
        schedule();
    }).observe(doc, { subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'id'] });
    doc.addEventListener('DOMContentLoaded', () => {
        if (useGeneric) doc.querySelectorAll('[id],[class]').forEach(collect);
        tick();
    });
}
