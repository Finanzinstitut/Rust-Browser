// oxide: die Schnittstellen einer Webseite (DOM, Ereignisse, Netz, Speicher), gebaut aus den Grundbefehlen in `web.rs`.
(function () {
  "use strict";
  const G = globalThis, D = G["%dom"];
  const def = (o, m) => { for (const k of Reflect.ownKeys(m)) { const d = Object.getOwnPropertyDescriptor(m, k); d.enumerable = typeof k === "string"; Object.defineProperty(o, k, d); } };
  const give = (name, v) => { if (typeof v === "function" && v.prototype && !Object.hasOwn(v.prototype, Symbol.toStringTag)) Object.defineProperty(v.prototype, Symbol.toStringTag, { value: name, configurable: true }); return Object.defineProperty(G, name, { value: v, writable: true, configurable: true, enumerable: false }); };
  const lazy = (name, f) => Object.defineProperty(G, name, { get: f, configurable: true, enumerable: true });
  const S = Symbol("intern"), H = Symbol("listeners"), str = v => v == null ? "" : String(v);
  const kebab = s => s.startsWith("--") ? s : s.replace(/[A-Z]/g, c => "-" + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, "-$1-"), camel = s => s.replace(/^-(ms-)/, "$1").replace(/-([a-z])/g, (_, c) => c.toUpperCase());
  const doc = D.root();
  let upgrade = () => {}, act = () => {};
  const own = n => n[S] || (n[S] = {});

  class DOMException extends Error { constructor(m = "", name = "Error") { super(m); Object.defineProperty(this, "name", { value: name, configurable: true }); this.code = { NotFoundError: 8, SyntaxError: 12, AbortError: 20, QuotaExceededError: 22, NotSupportedError: 9, InvalidStateError: 11 }[name] || 0; } }
  give("DOMException", DOMException);

  // --- Ereignisse ------------------------------------------------------------------------------
  const E = Symbol("event");
  class Event {
    constructor(type, o) {
      if (!arguments.length) throw new TypeError("Failed to construct 'Event': 1 argument required");
      o = o || {}; this[E] = { target: null, now: null, phase: 0, stop: 0, prevented: false, path: [], trusted: false, passive: false };
      this.type = String(type); this.bubbles = !!o.bubbles; this.cancelable = !!o.cancelable; this.composed = !!o.composed; this.timeStamp = D.now();
      const add = this.constructor.fields; if (add) for (const k in add) this[k] = k in o ? o[k] : add[k];
    }
    get target() { return this[E].target; } get srcElement() { return this[E].target; } get currentTarget() { return this[E].now; }
    get eventPhase() { return this[E].phase; } get defaultPrevented() { return this[E].prevented; } get isTrusted() { return this[E].trusted; }
    get returnValue() { return !this[E].prevented; } set returnValue(v) { if (!v) this.preventDefault(); }
    get cancelBubble() { return this[E].stop > 0; } set cancelBubble(v) { if (v) this.stopPropagation(); }
    preventDefault() { if (this.cancelable && !this[E].passive) this[E].prevented = true; }
    stopPropagation() { this[E].stop = Math.max(1, this[E].stop); } stopImmediatePropagation() { this[E].stop = 2; }
    composedPath() { return this[E].path.slice(); }
    initEvent(t, b, c) { this.type = t; this.bubbles = !!b; this.cancelable = !!c; }
    getModifierState(k) { return !!({ Shift: this.shiftKey, Control: this.ctrlKey, Alt: this.altKey, Meta: this.metaKey })[k]; }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 }); Object.assign(Event.prototype, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
  give("Event", Event);
  const kind = (name, Base, fields, more) => { const C = { [name]: class extends Base {} }[name]; C.fields = { ...Base.fields, ...fields }; if (more) def(C.prototype, more); give(name, C); return C; };
  const mod = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const CustomEvent = kind("CustomEvent", Event, { detail: null }, { initCustomEvent(t, b, c, d) { this.initEvent(t, b, c); this.detail = d; } });
  const UIEvent = kind("UIEvent", Event, { view: null, detail: 0, which: 0 });
  const MouseEvent = kind("MouseEvent", UIEvent, { ...mod, clientX: 0, clientY: 0, screenX: 0, screenY: 0, movementX: 0, movementY: 0, button: 0, buttons: 0, relatedTarget: null }, {
    get x() { return this.clientX; }, get y() { return this.clientY; }, get pageX() { return this.clientX + G.scrollX; }, get pageY() { return this.clientY + G.scrollY; },
    get offsetX() { const r = this.target && this.target.getBoundingClientRect ? this.target.getBoundingClientRect() : { left: 0 }; return this.clientX - r.left; }, get offsetY() { const r = this.target && this.target.getBoundingClientRect ? this.target.getBoundingClientRect() : { top: 0 }; return this.clientY - r.top; },
    initMouseEvent(t, b, c, view, detail, sx, sy, x, y) { this.initEvent(t, b, c); this.clientX = x || 0; this.clientY = y || 0; },
  });
  const PointerEvent = kind("PointerEvent", MouseEvent, { pointerId: 1, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0, pointerType: "mouse", isPrimary: true }, { getCoalescedEvents() { return [this]; } });
  const WheelEvent = kind("WheelEvent", MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }, { get wheelDelta() { return -this.deltaY; }, get wheelDeltaY() { return -this.deltaY; } });
  kind("DragEvent", MouseEvent, { dataTransfer: null });
  const KeyboardEvent = kind("KeyboardEvent", UIEvent, { ...mod, key: "", code: "", location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0 });
  const InputEvent = kind("InputEvent", UIEvent, { data: null, inputType: "", isComposing: false, dataTransfer: null });
  const FocusEvent = kind("FocusEvent", UIEvent, { relatedTarget: null });
  const SubmitEvent = kind("SubmitEvent", Event, { submitter: null });
  const MessageEvent = kind("MessageEvent", Event, { data: null, origin: "", lastEventId: "", source: null, ports: [] });
  const ProgressEvent = kind("ProgressEvent", Event, { lengthComputable: false, loaded: 0, total: 0 });
  const ErrorEvent = kind("ErrorEvent", Event, { message: "", filename: "", lineno: 0, colno: 0, error: null });
  const PopStateEvent = kind("PopStateEvent", Event, { state: null }), HashChangeEvent = kind("HashChangeEvent", Event, { oldURL: "", newURL: "" });
  const ClipboardEvent = kind("ClipboardEvent", Event, { clipboardData: null }), PageTransitionEvent = kind("PageTransitionEvent", Event, { persisted: false });
  kind("CompositionEvent", UIEvent, { data: "" }); kind("TouchEvent", UIEvent, { ...mod, touches: [], targetTouches: [], changedTouches: [] }); kind("StorageEvent", Event, { key: null, oldValue: null, newValue: null, url: "", storageArea: null });
  const AnimationEvent = kind("AnimationEvent", Event, { animationName: "", elapsedTime: 0, pseudoElement: "" }), TransitionEvent = kind("TransitionEvent", Event, { propertyName: "", elapsedTime: 0, pseudoElement: "" });
  kind("PromiseRejectionEvent", Event, { promise: null, reason: undefined }); const MediaQueryListEvent = kind("MediaQueryListEvent", Event, { matches: false, media: "" }); kind("BeforeUnloadEvent", Event, {}); const ToggleEvent = kind("ToggleEvent", Event, { oldState: "", newState: "" });

  const report = e => { try { D.report(e); const ev = new ErrorEvent("error", { cancelable: true, message: str(e && e.message || e), error: e }); if (!reporting) { reporting = true; try { fire(G, ev); } finally { reporting = false; } } } catch (x) { reporting = false; } };
  let reporting = false;
  const add = (t, type, f, o) => {
    if (f == null) return; const cap = typeof o === "object" && o ? !!o.capture : !!o; o = typeof o === "object" && o || {}; type = String(type);
    if (o.signal && o.signal.aborted) return;
    const all = t[H] || (Object.defineProperty(t, H, { value: Object.create(null) }), t[H]), l = all[type] || (all[type] = []);
    if (l.some(x => x.f === f && x.cap === cap)) return; l.push({ f, cap, once: !!o.once, passive: !!o.passive });
    if (o.signal) add(o.signal, "abort", () => drop(t, type, f, cap));
  };
  const drop = (t, type, f, o) => { const cap = typeof o === "object" && o ? !!o.capture : !!o, l = t[H] && t[H][type]; if (!l) return; const i = l.findIndex(x => x.f === f && x.cap === cap); if (i >= 0) { l[i].gone = true; t[H][type] = l.filter((_, j) => j !== i); } };
  // Attribute wie onclick="…"
  const inline = (t, type) => {
    const n = t === G ? doc.body : t; if (!n || !n.nodeType) return; const src = D.attr(n, "on" + type); if (src == null) return;
    const s = own(n), have = (s.inline || (s.inline = {}))[type]; if (have && have.src === src) return have.f;
    let f; try { const g = new Function("event", "$el", "$form", "$doc", "with($doc){with($form||{}){with($el){return (function(event){" + src + "\n}).call($el,event)}}}"); f = function (ev) { return g.call(this, ev, n, n.form, doc); }; } catch (e) { report(e); }
    s.inline[type] = { src, f }; return f;
  };
  const invoke = (t, ev, cap) => {
    const st = ev[E], l = t[H] && t[H][ev.type]; st.now = t;
    if (!cap && st.stop < 2) {
      const own1 = t[S] && t[S].on && t[S].on[ev.type], h = own1 !== undefined ? own1 : inline(t, ev.type);
      if (typeof h === "function") try { const r = ev.type === "error" && t === G ? h.call(t, ev.message, ev.filename, ev.lineno, ev.colno, ev.error) : h.call(t, ev); if (r === false && ev.type !== "error" || r === true && ev.type === "error" && t === G) ev.preventDefault(); } catch (e) { report(e); }
    }
    if (l) for (const x of l.slice()) { if (st.stop === 2) break; if (x.gone || x.cap !== cap) continue; if (x.once) drop(t, ev.type, x.f, x.cap); st.passive = x.passive; const old = G.event; G.event = ev; try { typeof x.f === "function" ? x.f.call(t, ev) : x.f.handleEvent(ev); } catch (e) { report(e); } G.event = old; st.passive = false; }
  };
  const fire = (t, ev) => {
    const st = ev[E]; st.target = t; st.stop = 0; const path = [t];
    if (t.nodeType) { let n = t; for (;;) { const p = D.parent(n) || n[S] && n[S].host; if (!p) break; path.push(p); n = p; } if (n === doc && ev.type !== "load") path.push(G); }
    st.path = path; st.phase = 1;
    for (let i = path.length - 1; i > 0 && !st.stop; i--) invoke(path[i], ev, true);
    st.phase = 2; if (!st.stop) invoke(t, ev, true); if (!st.stop) invoke(t, ev, false);
    if (ev.bubbles) { st.phase = 3; for (let i = 1; i < path.length && !st.stop; i++) invoke(path[i], ev, false); }
    st.phase = 0; st.now = null; return !st.prevented;
  };
  const sure = (t, C, type, o) => { const e = new C(type, o); e[E].trusted = true; return fire(t, e); };
  class EventTarget {
    addEventListener(t, f, o) { add(this || G, t, f, o); } removeEventListener(t, f, o) { drop(this || G, t, f, o); }
    dispatchEvent(ev) { if (!ev || !ev[E]) throw new TypeError("parameter 1 is not of type 'Event'."); ev[E].prevented = false; const t = this || G, r = fire(t, ev); if (ev.type === "click" && t.nodeType === 1 && r) act(t, ev); return r; }
  }
  give("EventTarget", EventTarget);
  const handlers = (P, names) => { for (const n of names.split(" ")) Object.defineProperty(P, "on" + n, { get() { const t = this || G, s = t[S] && t[S].on; return s && s[n] !== undefined ? s[n] : inline(t, n) || null; }, set(f) { const s = own(this || G); (s.on || (s.on = {}))[n] = typeof f === "function" || f && typeof f === "object" ? f : null; }, configurable: true, enumerable: true }); };
  const EV = "abort animationend animationiteration animationstart auxclick beforeinput blur cancel canplay canplaythrough change click close contextmenu copy cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange ended error focus focusin focusout formdata gotpointercapture input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart lostpointercapture mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress ratechange reset resize scroll scrollend seeked seeking select selectionchange selectstart stalled submit suspend timeupdate toggle touchcancel touchend touchmove touchstart transitioncancel transitionend transitionrun transitionstart volumechange waiting wheel";

  // --- Listen ----------------------------------------------------------------------------------
  const listed = (name, more) => { const P = Object.create(Array.prototype); def(P, { item(i) { return this[i] ?? null; }, get [Symbol.toStringTag]() { return name; }, ...more }); const C = { [name]: function () { throw new TypeError("Illegal constructor"); } }[name]; C.prototype = P; P.constructor = C; give(name, C); return P; };
  const NL = listed("NodeList"), HC = listed("HTMLCollection", { namedItem(k) { return this.find(e => e.id === k || D.attr(e, "name") === k) ?? null; } });
  const still = l => Object.setPrototypeOf(l, NL);
  // Listen, die sich mit der Seite ändern; der Inhalt wird erst beim Hinsehen geholt.
  const live = (get, P = HC) => {
    let have, at = -1; const now = () => { const v = D.version(); if (v !== at) { have = Object.setPrototypeOf(get(), P); at = v; } return have; };
    return new Proxy(Object.setPrototypeOf([], P), {
      get(_, k) { const l = now(); if (typeof k === "string" && !(k in l) && P === HC) return l.namedItem(k) ?? undefined; const v = l[k]; return typeof v === "function" ? v.bind(l) : v; },
      has(_, k) { return k in now(); }, ownKeys() { const l = now(); return [...Object.keys(l), "length"]; }, set() { return true; },
      getOwnPropertyDescriptor(_, k) { return k === "length" ? { value: now().length, writable: true, enumerable: false, configurable: false } : k in now() && typeof k === "string" ? { value: now()[k], writable: true, enumerable: true, configurable: true } : undefined; },
    });
  };
  const keep = (n, k, f) => { const s = own(n); return s[k] || (s[k] = f()); };

  // --- Änderungen am Baum ----------------------------------------------------------------------
  let watchers = [], customs = new Map, waiting = false;
  const note = (type, target, more) => { for (const w of watchers) for (const [t, o] of w.on) { if (t !== target && !(o.subtree && D.contains(t, target))) continue; if (type === "childList" ? !o.childList : type === "attributes" ? !(o.attributes ?? (o.attributeOldValue || o.attributeFilter)) || o.attributeFilter && !o.attributeFilter.includes(more.attributeName) : !(o.characterData ?? o.characterDataOldValue)) continue; w.records.push({ type, target, addedNodes: still([]), removedNodes: still([]), previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, oldValue: null, ...more }); if (!waiting) { waiting = true; queueMicrotask(tell); } break; } };
  const tell = () => { waiting = false; for (const w of [...watchers]) { const r = w.records; if (r.length) { w.records = []; try { w.f.call(w, r, w); } catch (e) { report(e); } } } };
  class MutationObserver { constructor(f) { this.f = f; this.records = []; this.on = new Map; } observe(t, o) { this.on.set(t, o || {}); if (!watchers.includes(this)) watchers.push(this); } disconnect() { this.on.clear(); this.records = []; watchers = watchers.filter(w => w !== this); } takeRecords() { const r = this.records; this.records = []; return r; } }
  give("MutationObserver", MutationObserver); give("WebKitMutationObserver", MutationObserver);
  const each = (n, f) => { if (customs.size) { const l = D.type(n) === 1 && D.tag(n).includes("-") ? [n] : []; for (const e of [...l, ...D.byTag(n, "*")]) if (customs.has(D.tag(e))) f(e); } };
  const joined = n => { if (customs.size && D.connected(n)) each(n, e => { upgrade(e); const s = own(e); if (!s.live && s.custom) { s.live = true; if (e.connectedCallback) try { e.connectedCallback(); } catch (x) { report(x); } } }); };
  const left = n => { each(n, e => { const s = own(e); if (s.live && !D.connected(e)) { s.live = false; if (e.disconnectedCallback) try { e.disconnectedCallback(); } catch (x) { report(x); } } }); };
  const put = (p, c, before) => {
    if (!c || !c.nodeType) throw new TypeError("Failed to execute 'appendChild' on 'Node': parameter 1 is not of type 'Node'.");
    if (before && D.parent(before) !== p) throw new DOMException("The node before which the new node is to be inserted is not a child of this node.", "NotFoundError");
    if (c === before) before = D.next(c);
    const type = D.type(c), list = type === 11 ? D.kids(c) : [c];
    for (const x of list) { const from = D.parent(x); if (from) { if (watchers.length) note("childList", from, { removedNodes: still([x]), previousSibling: D.prev(x), nextSibling: D.next(x) }); D.remove(x); left(x); } D.insert(p, x, before || null); }
    if (watchers.length && list.length) note("childList", p, { addedNodes: still(list), previousSibling: D.prev(list[0]), nextSibling: D.next(list[list.length - 1]) });
    for (const x of list) joined(x); return c;
  };
  const cut = c => { const p = D.parent(c); if (!p) return; if (watchers.length) note("childList", p, { removedNodes: still([c]), previousSibling: D.prev(c), nextSibling: D.next(c) }); D.remove(c); left(c); };
  const setA = (n, k, v) => { v = String(v); const w = watchers.length, c = customs.size && own(n).custom, old = w || c ? D.attr(n, k) : null; D.setAttr(n, k, v); if (w) note("attributes", n, { attributeName: k, oldValue: old }); if (c) changed(n, k, old, v); };
  const delA = (n, k) => { const old = D.attr(n, k); if (old === null) return; D.delAttr(n, k); if (watchers.length) note("attributes", n, { attributeName: k, oldValue: old }); if (customs.size && own(n).custom) changed(n, k, old, null); };
  const changed = (n, k, old, v) => { const c = own(n).custom; if (c && c.watch.includes(k) && n.attributeChangedCallback) try { n.attributeChangedCallback(k, old, v, null); } catch (e) { report(e); } };
  const nodes = l => { if (l.length === 1 && l[0] && l[0].nodeType) return l[0]; const f = D.fragment(); for (const x of l) put(f, x && x.nodeType ? x : D.text(str(x === null ? "null" : x))); return f; };

  // --- Knoten ----------------------------------------------------------------------------------
  class Node extends EventTarget {
    constructor() { throw new TypeError("Illegal constructor"); }
    get nodeType() { return D.type(this); } get parentNode() { return D.parent(this); } get parentElement() { const p = D.parent(this); return p && D.type(p) === 1 ? p : null; }
    get childNodes() { return keep(this, "kids", () => live(() => D.kids(this), NL)); } get firstChild() { return D.first(this); } get lastChild() { return D.last(this); }
    get nextSibling() { return D.next(this); } get previousSibling() { return D.prev(this); } get ownerDocument() { return this === doc ? null : own(this).doc || doc; } get isConnected() { return D.connected(this); } get baseURI() { return D.base(); }
    get nodeValue() { return D.data(this); } set nodeValue(v) { if (D.data(this) !== null) this.data = v; }
    get textContent() { return this === doc ? null : D.content_text(this); }
    set textContent(v) { v = str(v); if (D.data(this) !== null) { this.data = v; return; } const old = watchers.length || customs.size ? D.kids(this) : []; for (const c of old) cut(c); D.setText(this, v); if (watchers.length && D.first(this)) note("childList", this, { addedNodes: still([D.first(this)]) }); }
    hasChildNodes() { return D.first(this) !== null; } appendChild(c) { return put(this, c); } insertBefore(c, b) { return put(this, c, b); }
    removeChild(c) { if (!c || !c.nodeType || D.parent(c) !== this) throw new DOMException("Failed to execute 'removeChild' on 'Node': The node to be removed is not a child of this node.", "NotFoundError"); cut(c); return c; }
    replaceChild(c, old) { if (D.parent(old) !== this) throw new DOMException("The node to be replaced is not a child of this node.", "NotFoundError"); if (c !== old) { put(this, c, old); cut(old); } return old; }
    cloneNode(deep) { const c = D.copy(this, !!deep); each(c, upgrade); return c; } contains(n) { return !!n && !!n.nodeType && D.contains(this, n); } getRootNode() { let n = this, p; while ((p = D.parent(n))) n = p; return n; }
    isSameNode(n) { return n === this; } isEqualNode(n) { return !!n && D.html(this, true) === D.html(n, true) && this.nodeType === n.nodeType; } normalize() { let c = D.first(this); while (c) { const n = D.next(c); if (D.type(c) === 3) { if (!D.data(c)) cut(c); else if (n && D.type(n) === 3) { c.data += n.data; cut(n); continue; } } else c.normalize(); c = n; } }
    compareDocumentPosition(n) { if (n === this) return 0; if (D.contains(this, n)) return 20; if (D.contains(n, this)) return 10; if (this.getRootNode() !== n.getRootNode()) return 37; return D.order(this, n) < 0 ? 4 : 2; }
    lookupNamespaceURI() { return null; } isDefaultNamespace() { return true; }
  }
  give("Node", Node); { const c = { ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16 }; Object.assign(Node, c); Object.assign(Node.prototype, c); }
  const parentMix = {
    get children() { return keep(this, "els", () => live(() => D.elements(this))); }, get childElementCount() { return D.elements(this).length; }, get firstElementChild() { return D.elements(this)[0] ?? null; }, get lastElementChild() { return D.elements(this).at(-1) ?? null; },
    querySelector(s) { return D.query(this, String(s), false); }, querySelectorAll(s) { return still(D.query(this, String(s), true)); },
    append(...l) { put(this, nodes(l)); }, prepend(...l) { put(this, nodes(l), D.first(this)); }, replaceChildren(...l) { for (const c of D.kids(this)) cut(c); if (l.length) put(this, nodes(l)); },
  };
  const childMix = {
    remove() { cut(this); }, before(...l) { const p = D.parent(this); if (p) put(p, nodes(l), this); }, after(...l) { const p = D.parent(this); if (p) { const f = nodes(l); let n = D.next(this); if (n === f) n = D.next(n); put(p, f, n); } },
    replaceWith(...l) { const p = D.parent(this); if (p) { const f = nodes(l); if (f !== this) { put(p, f, this); cut(this); } } }, get nextElementSibling() { return D.nextEl(this, false); }, get previousElementSibling() { return D.nextEl(this, true); },
  };
  class CharacterData extends Node {
    get data() { return D.data(this); } set data(v) { const old = D.data(this); v = str(v); D.setData(this, v); if (watchers.length) note("characterData", this, { oldValue: old }); }
    get length() { return D.data(this).length; } appendData(s) { this.data += s; } deleteData(a, n) { this.replaceData(a, n, ""); } insertData(a, s) { this.replaceData(a, 0, s); } replaceData(a, n, s) { const d = this.data; this.data = d.slice(0, a) + s + d.slice(a + n); } substringData(a, n) { return this.data.substr(a, n); }
  }
  give("CharacterData", CharacterData); def(CharacterData.prototype, childMix);
  const Text = give2("Text", class Text extends CharacterData { constructor(s = "") { return D.text(str(s)); } get nodeName() { return "#text"; } get wholeText() { return this.data; } splitText(i) { const d = this.data, t = D.text(d.slice(i)); this.data = d.slice(0, i); const p = D.parent(this); if (p) put(p, t, D.next(this)); return t; } });
  const Comment = give2("Comment", class Comment extends CharacterData { constructor(s = "") { return D.comment(str(s)); } get nodeName() { return "#comment"; } });
  function give2(n, C) { give(n, C); return C; }
  const DocumentFragment = give2("DocumentFragment", class DocumentFragment extends Node { constructor() { return D.fragment(); } get nodeName() { return "#document-fragment"; } getElementById(id) { return D.query(this, "#" + CSS.escape(id), false); } });
  def(DocumentFragment.prototype, parentMix);
  const ShadowRoot = give2("ShadowRoot", class ShadowRoot extends DocumentFragment { constructor() { super(); } get host() { return own(this).host; } get mode() { return own(this).mode; } get innerHTML() { return D.html(this); } set innerHTML(h) { D.setHtml(this, str(h)); joined(this); } get activeElement() { return null; } get adoptedStyleSheets() { return W.adopted(this); } set adoptedStyleSheets(l) { W.adopted(this, l); D.adopt(this, own(this).sheets.map(s => { if (!s.no) { s.no = ++W.sheets; D.give(s.no, s.text()); } return s.no; }).join()); } get styleSheets() { return []; } getSelection() { return G.getSelection(); } elementFromPoint(x, y) { return doc.elementFromPoint(x, y); } });

  // --- Klassen, Angaben, Stil --------------------------------------------------------------------
  class DOMTokenList {
    constructor(n, k) { Object.defineProperty(this, S, { value: [n, k] }); }
    get value() { return D.attr(...this[S]) ?? ""; } set value(v) { setA(...this[S], v); } get length() { return words(this.value).length; } toString() { return this.value; }
    item(i) { return words(this.value)[i] ?? null; } contains(c) { return words(this.value).includes(String(c)); }
    add(...l) { const w = words(this.value), n = w.length; for (const c of l) { ok(c); w.includes(String(c)) || w.push(String(c)); } if (w.length !== n) this.value = w.join(" "); } remove(...l) { const w = words(this.value), r = w.filter(c => !l.some(x => String(x) === c)); if (r.length !== w.length) this.value = r.join(" "); }
    toggle(c, on) { const has = this.contains(c); if (has && on !== true) { this.remove(c); return false; } if (!has && on !== false) { this.add(c); return true; } return has; }
    replace(a, b) { const w = words(this.value), i = w.indexOf(a); if (i < 0) return false; w[i] = b; this.value = [...new Set(w)].join(" "); return true; } supports() { return true; }
    forEach(f, t) { words(this.value).forEach((c, i) => f.call(t, c, i, this)); } *[Symbol.iterator]() { yield* words(this.value); } *values() { yield* words(this.value); } *keys() { yield* words(this.value).keys(); } *entries() { yield* words(this.value).entries(); }
  }
  const ok = c => { if (c === "") throw new DOMException("The token provided must not be empty.", "SyntaxError"); if (/\s/.test(c)) throw new DOMException("The token provided ('" + c + "') contains HTML space characters", "InvalidCharacterError"); };
  const words = s => { const l = s.trim().split(/\s+/); return l[0] === "" ? [] : [...new Set(l)]; };
  give("DOMTokenList", DOMTokenList);
  const PROPS = [...new Set([...D.names(), ..."align-content align-items align-self all animation animation-delay animation-direction animation-duration animation-fill-mode animation-iteration-count animation-name animation-play-state animation-timing-function appearance aspect-ratio backdrop-filter backface-visibility background background-attachment background-blend-mode background-clip background-color background-image background-origin background-position background-position-x background-position-y background-repeat background-size border border-bottom border-bottom-color border-bottom-left-radius border-bottom-right-radius border-bottom-style border-bottom-width border-collapse border-color border-image border-left border-left-color border-left-style border-left-width border-radius border-right border-right-color border-right-style border-right-width border-spacing border-style border-top border-top-color border-top-left-radius border-top-right-radius border-top-style border-top-width border-width bottom box-shadow box-sizing break-after break-before break-inside caption-side caret-color clear clip clip-path color column-count column-gap column-width columns contain content cursor direction display empty-cells fill fill-opacity filter flex flex-basis flex-direction flex-flow flex-grow flex-shrink flex-wrap float font font-family font-feature-settings font-size font-stretch font-style font-variant font-weight gap grid grid-area grid-auto-columns grid-auto-flow grid-auto-rows grid-column grid-column-end grid-column-gap grid-column-start grid-gap grid-row grid-row-end grid-row-gap grid-row-start grid-template grid-template-areas grid-template-columns grid-template-rows height hyphens inset isolation justify-content justify-items justify-self left letter-spacing line-height list-style list-style-image list-style-position list-style-type margin margin-bottom margin-left margin-right margin-top mask mask-image mask-position mask-size max-height max-width min-height min-width mix-blend-mode object-fit object-position offset opacity order outline outline-color outline-offset outline-style outline-width overflow overflow-anchor overflow-wrap overflow-x overflow-y overscroll-behavior padding padding-bottom padding-left padding-right padding-top perspective perspective-origin place-content place-items place-self pointer-events position quotes resize right rotate row-gap scale scroll-behavior scroll-margin scroll-snap-align scroll-snap-type stroke stroke-dasharray stroke-dashoffset stroke-width tab-size table-layout text-align text-anchor text-decoration text-decoration-color text-decoration-line text-indent text-overflow text-rendering text-shadow text-transform text-underline-offset top touch-action transform transform-box transform-origin transform-style transition transition-delay transition-duration transition-property transition-timing-function translate unicode-bidi user-select vertical-align visibility white-space widows width will-change word-break word-spacing word-wrap writing-mode z-index zoom".split(" ")])];
  class CSSStyleDeclaration {
    constructor(read, write) { Object.defineProperty(this, S, { value: { read, write, src: null, map: new Map } }); }
    getPropertyValue(k) { const s = this[S]; k = String(k); if (!k.startsWith("--")) k = k.toLowerCase(); return s.comp ? s.comp(k) : read(this).get(k)?.[0] ?? short(read(this), k); }
    getPropertyPriority(k) { return this[S].comp ? "" : read(this).get(String(k))?.[1] ? "important" : ""; }
    setProperty(k, v, p) { if (this[S].comp) return; k = String(k); if (!k.startsWith("--")) k = k.toLowerCase(); v = str(v).trim(); if (v === "") { this.removeProperty(k); return; } const m = read(this); let old = m.get(k); if (old && old[0] === v && old[1] === (p === "important")) return; if (!old) for (const x of [...m.keys()]) if (x.startsWith(k + "-") && !k.startsWith("--")) m.delete(x); m.set(k, [v, p === "important"]); save(this); }
    removeProperty(k) { if (this[S].comp) return ""; const m = read(this), old = m.get(k); let hit = m.delete(k); if (!k.startsWith("--")) for (const x of [...m.keys()]) if (x.startsWith(k + "-")) hit = m.delete(x); if (hit) save(this); return old ? old[0] : ""; }
    get cssText() { return this[S].comp ? "" : out(read(this)); } set cssText(v) { const s = this[S]; if (s.comp) return; s.map = parse(str(v)); save(this); }
    get length() { return this[S].comp ? PROPS.length : read(this).size; } item(i) { return (this[S].comp ? PROPS : [...read(this).keys()])[i] ?? ""; } get parentRule() { return null; } *[Symbol.iterator]() { yield* this[S].comp ? PROPS : read(this).keys(); }
    get cssFloat() { return this.getPropertyValue("float"); } set cssFloat(v) { this.setProperty("float", v); }
  }
  // margin-top steht vielleicht nur in margin
  const short = (m, k) => { const x = /^(margin|padding)-(top|right|bottom|left)$/.exec(k); if (x && m.has(x[1])) { const l = m.get(x[1])[0].split(/\s+/); return { top: l[0], right: l[1] ?? l[0], bottom: l[2] ?? l[0], left: l[3] ?? l[1] ?? l[0] }[x[2]]; } return ""; };
  const parse = s => { const m = new Map; for (const [k, v, p] of D.decls(s)) { m.delete(k); m.set(k, [v, p]); } return m; };
  const out = m => { let s = ""; for (const [k, [v, p]] of m) s += (s && " ") + k + ": " + v + (p ? " !important" : "") + ";"; return s; };
  const read = c => { const s = c[S], t = s.read(); if (t !== s.src) { s.src = t; s.map = t ? parse(t) : new Map; } return s.map; };
  const save = c => { const s = c[S]; s.src = out(s.map); s.write(s.src); };
  for (const p of PROPS) { const d = { get() { return this.getPropertyValue(p); }, set(v) { this.setProperty(p, v); }, enumerable: true, configurable: true }; Object.defineProperty(CSSStyleDeclaration.prototype, camel(p), d); if (p.includes("-")) Object.defineProperty(CSSStyleDeclaration.prototype, p, { ...d, enumerable: false }); }
  for (const p of ["transform", "transition", "animation", "filter", "appearance", "user-select", "box-shadow", "transform-origin", "backface-visibility", "perspective", "flex", "box-sizing", "mask-image", "line-clamp", "tap-highlight-color", "text-fill-color", "overflow-scrolling", "font-smoothing"]) Object.defineProperty(CSSStyleDeclaration.prototype, camel("webkit-" + p), { get() { return this.getPropertyValue(PROPS.includes(p) ? p : "-webkit-" + p); }, set(v) { this.setProperty(PROPS.includes(p) ? p : "-webkit-" + p, v); }, configurable: true });
  give("CSSStyleDeclaration", CSSStyleDeclaration);
  give("getComputedStyle", (n, pseudo) => { if (!n || !n.nodeType) throw new TypeError("parameter 1 is not of type 'Element'."); const c = new CSSStyleDeclaration(() => "", () => {}); c[S].comp = k => pseudo ? "" : D.style(n, k === "transform" ? k : k); return c; });
  const rect = (x, y, w, h) => new DOMRect(x, y, w, h);
  class DOMRect { constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; } get left() { return Math.min(this.x, this.x + this.width); } get top() { return Math.min(this.y, this.y + this.height); } get right() { return Math.max(this.x, this.x + this.width); } get bottom() { return Math.max(this.y, this.y + this.height); } toJSON() { const { x, y, width, height, top, right, bottom, left } = this; return { x, y, width, height, top, right, bottom, left }; } static fromRect(r = {}) { return new DOMRect(r.x, r.y, r.width, r.height); } }
  give("DOMRect", DOMRect); give("DOMRectReadOnly", DOMRect);
  const W = G["%web"] = { D, S, E, H, G, doc, def, give, give2, lazy, own, keep, live, still, str, kebab, camel, Node, Event, EventTarget, fire, sure, add, drop, handlers, EV, put, cut, setA, delA, nodes, joined, left, each, note, watchers: () => watchers, customs, parentMix, childMix, DocumentFragment, ShadowRoot, Text, Comment, CharacterData, DOMTokenList, CSSStyleDeclaration, DOMException, DOMRect, rect, HC, NL, report, words,
    MouseEvent, PointerEvent, AnimationEvent, TransitionEvent, WheelEvent, KeyboardEvent, InputEvent, FocusEvent, SubmitEvent, MessageEvent, ProgressEvent, PopStateEvent, HashChangeEvent, ClipboardEvent, PageTransitionEvent, MediaQueryListEvent, ToggleEvent, UIEvent };
  G["%web"].late = (u, a) => { upgrade = u; act = a; };
})();
