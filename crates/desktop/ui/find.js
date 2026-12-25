// Suche in der Seite: `window.find` gibt es in Servo nicht.
window.find ||= (text, matchCase, back) => {
    const sel = getSelection(), want = text.toLowerCase();
    if (!want || !document.body) return false;
    const shown = n => {
        const p = n.parentElement;
        return p && !p.closest('script,style,noscript,textarea,select') && p.getClientRects().length > 0;
    };
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), nodes = [];
    let all = '';
    for (let n; (n = walk.nextNode());) {
        if (!n.data.trim() || !shown(n)) continue;
        nodes.push([all.length, n]);
        all += n.data.toLowerCase();
    }
    let from = back ? all.length : 0;
    if (sel.rangeCount) {
        const r = sel.getRangeAt(0), hit = nodes.find(([, n]) => n === r.startContainer);
        if (hit) from = hit[0] + r.startOffset + (back ? -1 : 1);
    }
    let at = back ? (from < 0 ? -1 : all.lastIndexOf(want, from)) : all.indexOf(want, from);
    if (at < 0) at = back ? all.lastIndexOf(want) : all.indexOf(want);
    if (at < 0) return false;
    const place = (i, end) => {
        const k = nodes.findLastIndex(([start]) => (end ? start < i : start <= i));
        return [nodes[k][1], i - nodes[k][0]];
    };
    const [a, b] = [place(at), place(at + want.length, true)];
    sel.setBaseAndExtent(...a, ...b);
    const box = sel.getRangeAt(0).getBoundingClientRect();
    if (box.top < 60 || box.bottom > innerHeight - 60) a[0].parentElement.scrollIntoView({ block: 'center' });
    return true;
};
