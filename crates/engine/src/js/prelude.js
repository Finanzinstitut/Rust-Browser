// oxide: Teile der Standardbibliothek, die sich in JavaScript kürzer sagen lassen.
(function () {
  const G = globalThis, def = (o, m) => { for (const k of Reflect.ownKeys(m)) { const d = Object.getOwnPropertyDescriptor(m, k); d.enumerable = false; Object.defineProperty(o, k, d); } };
  const int = n => { n = Math.trunc(Number(n)); return n !== n ? 0 : n; };
  const rel = (n, len, d) => n === undefined ? d : (n = int(n)) < 0 ? Math.max(0, len + n) : Math.min(n, len);

  def(Array.prototype, {
    at(i) { i = int(i); return this[i < 0 ? i + this.length : i]; },
    flatMap(f, t) { return this.map(f, t).flat(); },
    findLast(f, t) { for (let i = this.length - 1; i >= 0; i--) if (f.call(t, this[i], i, this)) return this[i]; },
    findLastIndex(f, t) { for (let i = this.length - 1; i >= 0; i--) if (f.call(t, this[i], i, this)) return i; return -1; },
    copyWithin(to, a, b) { const l = this.slice(a, b), n = this.length; to = rel(to, n, 0); for (let i = 0; i < l.length && to + i < n; i++) this[to + i] = l[i]; return this; },
    toSorted(f) { return [...this].sort(f); }, toReversed() { return [...this].reverse(); },
    toSpliced(...a) { const c = [...this]; c.splice(...a); return c; }, with(i, v) { const c = [...this]; c[i < 0 ? i + c.length : i] = v; return c; },
    toLocaleString() { return this.map(x => x == null ? "" : x.toLocaleString()).join(","); },
  });
  Array.fromAsync = async (it, f) => { const o = []; for await (const x of it[Symbol.asyncIterator] || it[Symbol.iterator] ? it : Array.from(it)) o.push(f ? await f(x, o.length) : x); return o; };
  Object.groupBy = (it, f) => { const o = Object.create(null); let i = 0; for (const x of it) (o[f(x, i++)] ||= []).push(x); return o; };
  Map.groupBy = (it, f) => { const o = new Map; let i = 0; for (const x of it) { const k = f(x, i++); o.has(k) ? o.get(k).push(x) : o.set(k, [x]); } return o; };
  def(Set.prototype, {
    union(o) { return new Set([...this, ...o.keys()]); }, intersection(o) { return new Set([...this].filter(x => o.has(x))); },
    difference(o) { return new Set([...this].filter(x => !o.has(x))); }, isSubsetOf(o) { return [...this].every(x => o.has(x)); },
    isSupersetOf(o) { return [...o.keys()].every(x => this.has(x)); }, isDisjointFrom(o) { return ![...this].some(x => o.has(x)); },
    symmetricDifference(o) { return new Set([...[...this].filter(x => !o.has(x)), ...[...o.keys()].filter(x => !this.has(x))]); },
  });

  const reg = new Map;
  Symbol.for = k => (k = String(k), reg.has(k) || reg.set(k, Symbol(k)), reg.get(k));
  Symbol.keyFor = s => { for (const [k, v] of reg) if (v === s) return k; };
  for (const n of ["match", "matchAll", "replace", "search", "split", "isConcatSpreadable", "unscopables", "dispose", "asyncDispose"]) Symbol[n] = Symbol("Symbol." + n);

  def(Promise.prototype, {
    catch(f) { return this.then(undefined, f); },
    finally(f) { return typeof f !== "function" ? this.then(f, f) : this.then(v => Promise.resolve(f()).then(() => v), e => Promise.resolve(f()).then(() => { throw e; })); },
  });
  const mk = (one, done) => function (it) { const C = typeof this === "function" ? this : Promise; return new C((ok, bad) => { const out = []; let n = 1, c = 0; for (const p of it) { const i = c++; let once = false; n++; out[i] = undefined; one(C.resolve(p), v => { if (once) return; once = true; out[i] = v; --n || done(ok, bad, out); }, ok, bad); } --n || done(ok, bad, out); }); };
  def(Promise, {
    all: mk((p, set, ok, bad) => p.then(set, bad), (ok, bad, o) => ok(o)),
    allSettled: mk((p, set) => p.then(value => set({ status: "fulfilled", value }), reason => set({ status: "rejected", reason })), (ok, bad, o) => ok(o)),
    race: mk((p, set, ok, bad) => p.then(ok, bad), () => {}),
    any: mk((p, set, ok) => p.then(ok, set), (ok, bad, o) => bad(new AggregateError(o, "All promises were rejected"))),
    withResolvers() { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; },
    try(f, ...a) { return new Promise(ok => ok(f(...a))); },
  });

  const TA = G["%TypedArray"], arr = Array.prototype;
  for (const n of ["forEach", "some", "every", "find", "findIndex", "findLast", "findLastIndex", "reduce", "reduceRight", "indexOf", "lastIndexOf", "includes", "join", "keys", "values", "entries", "at"]) def(TA, { [n]: arr[n] });
  def(TA, {
    [Symbol.iterator]: arr.values,
    map(f, t) { const o = new this.constructor(this.length); for (let i = 0; i < o.length; i++) o[i] = f.call(t, this[i], i, this); return o; },
    filter(f, t) { return new this.constructor(arr.filter.call(this, f, t)); },
    slice(a, b) { return new this.constructor(arr.slice.call(this, a, b)); },
    subarray(a, b) { const n = this.length, f = rel(a, n, 0), t = rel(b, n, n); return new this.constructor(this.buffer, this.byteOffset + f * this.BYTES_PER_ELEMENT, Math.max(0, t - f)); },
    set(l, at = 0) { for (let i = 0, n = l.length; i < n; i++) this[at + i] = l[i]; },
    fill(v, a, b) { for (let i = rel(a, this.length, 0), t = rel(b, this.length, this.length); i < t; i++) this[i] = v; return this; },
    reverse() { return this.set([...this].reverse()), this; }, sort(f) { return this.set([...this].sort(f || ((a, b) => a - b))), this; },
    toString() { return this.join(","); },
  });
  for (const n of ["Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array", "Float32Array", "Float64Array"]) { const C = G[n]; def(C, { from: (l, f) => new C(Array.from(l, f)), of: (...l) => new C(l) }); }
  ArrayBuffer.isView = v => v instanceof DataView || !!v && TA.isPrototypeOf(v);
  const views = { Int8: 1, Uint8: 1, Int16: 2, Uint16: 2, Int32: 4, Uint32: 4, Float32: 4, Float64: 8 };
  G.DataView = class DataView { constructor(b, at = 0, n = b.byteLength - at) { this.buffer = b; this.byteOffset = at; this.byteLength = n; } };
  for (const t in views) {
    const n = views[t], C = G[t + "Array"];
    DataView.prototype["get" + t] = function (i, le) { const b = new Uint8Array(this.buffer, this.byteOffset + i, n).slice(); if (!le) b.reverse(); return new C(b.buffer)[0]; };
    DataView.prototype["set" + t] = function (i, v, le) { const b = new Uint8Array(new C([v]).buffer); if (!le) b.reverse(); new Uint8Array(this.buffer, this.byteOffset + i, n).set(b); };
  }
  G.SharedArrayBuffer = undefined; delete G.SharedArrayBuffer;
  G.WeakRef = class WeakRef { #v; constructor(v) { this.#v = v; } deref() { return this.#v; } };
  G.FinalizationRegistry = class FinalizationRegistry { register() {} unregister() {} };
  G.BigInt = function BigInt(v) { return Math.trunc(Number(v)); }; def(BigInt.prototype, { valueOf() { return this; }, toString() { return "0"; } }); BigInt.asUintN = (n, v) => v; BigInt.asIntN = (n, v) => v;

  const It = Object.getPrototypeOf([].values());
  G.Iterator = function Iterator() {}; Iterator.prototype = It; Iterator.from = o => (function* () { yield* o; })();
  def(It, {
    map(f) { const s = this; return (function* () { let i = 0; for (const x of s) yield f(x, i++); })(); },
    filter(f) { const s = this; return (function* () { let i = 0; for (const x of s) if (f(x, i++)) yield x; })(); },
    take(n) { const s = this; return (function* () { if (n <= 0) return; for (const x of s) { yield x; if (--n <= 0) return; } })(); },
    drop(n) { const s = this; return (function* () { for (const x of s) if (n-- <= 0) yield x; })(); },
    flatMap(f) { const s = this; return (function* () { for (const x of s) yield* f(x); })(); },
    toArray() { return [...this]; }, forEach(f) { let i = 0; for (const x of this) f(x, i++); },
    some(f) { for (const x of this) if (f(x)) return true; return false; }, every(f) { for (const x of this) if (!f(x)) return false; return true; },
    find(f) { for (const x of this) if (f(x)) return x; }, reduce(f, a) { let first = arguments.length < 2; for (const x of this) { a = first ? x : f(a, x); first = false; } return a; },
  });

  // --- Sprache und Region ---
  const M = { de: ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"], en: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"] };
  const D = { de: ["Sonntag", "Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag"], en: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"] };
  const loc = l => { l = Array.isArray(l) ? l[0] : l; return l === undefined ? "de-DE" : String(l.baseName || l); }, de = l => l.startsWith("de"), two = n => String(n).padStart(2, "0");
  const group = (s, sep) => s.replace(/\B(?=(\d{3})+(?!\d))/g, sep);
  class NumberFormat {
    constructor(l, o = {}) { this.l = loc(l); this.o = o || {}; }
    format(n) {
      const o = this.o, d = de(this.l); n = Number(n); let end = "", start = "";
      if (n !== n) return "NaN"; if (!isFinite(n)) return (n < 0 ? "-" : "") + "∞";
      let min = o.minimumFractionDigits, max = o.maximumFractionDigits;
      if (o.style === "percent") { n *= 100; min ??= 0; max ??= Math.max(0, min); end = d ? " %" : "%"; }
      if (o.style === "currency") { min ??= max === undefined ? 2 : Math.min(2, max); max ??= Math.max(2, min); const s = { EUR: "€", USD: "$", GBP: "£", JPY: "¥" }[o.currency] || o.currency; d ? end = " " + s : start = s; }
      if (o.style === "unit") end = " " + ({ kilometer: "km", percent: "%", celsius: "°C", byte: "B", kilobyte: "kB", megabyte: "MB", gigabyte: "GB", second: "s", minute: "min", hour: "h" }[o.unit] || o.unit);
      if (o.notation === "compact") { const a = Math.abs(n); for (const [v, k, e] of [[1e9, " Mrd.", "B"], [1e6, " Mio.", "M"], [1e3, d ? "" : "", "K"]]) if (a >= v && (e !== "K" || !d)) { n /= v; end = d ? k : e; max ??= Math.abs(n) < 100 ? 1 : 0; break; } max ??= 0; }
      min ??= 0; max ??= Math.max(3, min);
      if (o.maximumSignificantDigits) { n = Number(n.toPrecision(o.maximumSignificantDigits)); max = 20; }
      let [a, b = ""] = Math.abs(n).toFixed(Math.min(max, 20)).split("."); while (b.length > min && b.endsWith("0")) b = b.slice(0, -1);
      a = a.padStart(o.minimumIntegerDigits || 1, "0"); if (o.useGrouping !== false) a = group(a, d ? "." : ",");
      return (n < 0 && /[1-9]/.test(a + b) ? "-" : o.signDisplay === "always" ? "+" : "") + start + a + (b && (d ? "," : ".") + b) + end;
    }
    formatToParts(n) { return [{ type: "integer", value: this.format(n) }]; }
    resolvedOptions() { return { locale: this.l, numberingSystem: "latn", ...this.o }; }
  }
  class DateTimeFormat {
    constructor(l, o = {}) { this.l = loc(l); this.o = o || {}; this.format = this.format.bind(this); }
    format(t) { return this.formatToParts(t).map(p => p.value).join(""); }
    formatToParts(t) {
      t = t === undefined ? new Date : new Date(t); if (isNaN(t)) throw new RangeError("Invalid time value");
      const o = { ...this.o }, d = de(this.l), lang = d ? "de" : "en", utc = o.timeZone === "UTC" || o.timeZone === "GMT", g = n => t["get" + (utc ? "UTC" : "") + n]();
      const ds = { full: { weekday: "long", day: "numeric", month: "long", year: "numeric" }, long: { day: "numeric", month: "long", year: "numeric" }, medium: d ? { day: "2-digit", month: "2-digit", year: "numeric" } : { day: "numeric", month: "short", year: "numeric" }, short: d ? { day: "2-digit", month: "2-digit", year: "2-digit" } : { day: "numeric", month: "numeric", year: "2-digit" } };
      if (o.dateStyle) Object.assign(o, ds[o.dateStyle]);
      if (o.timeStyle) Object.assign(o, { hour: "2-digit", minute: "2-digit" }, o.timeStyle !== "short" && { second: "2-digit" });
      if (!["weekday", "year", "month", "day", "hour", "minute", "second", "dateStyle", "timeStyle"].some(k => o[k])) o.year = o.month = o.day = "numeric";
      const out = [], put = (type, value) => out.push({ type, value: String(value) }), lit = v => out.push({ type: "literal", value: v });
      const word = o.month === "long" || o.month === "short", cut = (s, m, n) => m === "short" ? s.slice(0, n) : m === "narrow" ? s[0] : s;
      const day = o.day === "2-digit" ? two(g("Date")) : g("Date"), year = o.year === "2-digit" ? two(g("FullYear") % 100) : g("FullYear");
      const month = word ? cut(M[lang][g("Month")], o.month, 3) + (d && o.month === "short" && g("Month") !== 4 ? "." : "") : o.month === "2-digit" ? two(g("Month") + 1) : g("Month") + 1;
      if (o.weekday) { put("weekday", cut(D[lang][g("Day")], o.weekday, d ? 2 : 3)); if (o.day || o.month || o.year) lit(", "); }
      if (d) { if (o.day) { put("day", day); lit(o.month ? word ? ". " : "." : "."); } if (o.month) { put("month", month); if (o.year) lit(word ? " " : "."); else if (!word && o.day) lit("."); } if (o.year) put("year", year); }
      else if (word) { put("month", month); if (o.day) { lit(" "); put("day", day); } if (o.year) { lit(o.day ? ", " : " "); put("year", year); } }
      else { const l = [o.month && ["month", month], o.day && ["day", day], o.year && ["year", year]].filter(Boolean); l.forEach((p, i) => { i && lit("/"); put(...p); }); }
      if (o.hour || o.minute || o.second) {
        if (out.length) lit(", "); const h12 = o.hour12 ?? (o.hourCycle ? o.hourCycle.startsWith("h1") : !d), h = g("Hours"), l = [];
        if (o.hour) l.push(["hour", h12 ? (o.hour === "2-digit" ? two(h % 12 || 12) : h % 12 || 12) : two(h)]); if (o.minute) l.push(["minute", two(g("Minutes"))]); if (o.second) l.push(["second", two(g("Seconds"))]);
        l.forEach((p, i) => { i && lit(":"); put(...p); }); if (h12 && o.hour) { lit(" "); put("dayPeriod", h < 12 ? "AM" : "PM"); }
        if (o.timeZoneName) { lit(" "); put("timeZoneName", utc ? "UTC" : "MEZ"); }
      }
      return out;
    }
    formatRange(a, b) { return this.format(a) + " – " + this.format(b); }
    resolvedOptions() { return { locale: this.l, calendar: "gregory", numberingSystem: "latn", timeZone: "Europe/Berlin", ...this.o }; }
  }
  const units = { second: ["Sekunde", "Sekunden"], minute: ["Minute", "Minuten"], hour: ["Stunde", "Stunden"], day: ["Tag", "Tagen"], week: ["Woche", "Wochen"], month: ["Monat", "Monaten"], quarter: ["Quartal", "Quartalen"], year: ["Jahr", "Jahren"] };
  class RelativeTimeFormat {
    constructor(l, o = {}) { this.l = loc(l); this.o = o; }
    format(n, u) { u = u.replace(/s$/, ""); const a = Math.abs(n), past = n < 0 || Object.is(n, -0), auto = this.o.numeric === "auto"; if (de(this.l)) { if (auto && u === "day" && a <= 1) return ["gestern", "heute", "morgen"][n + 1]; return (past ? "vor " : "in ") + a + " " + units[u][a === 1 ? 0 : 1]; } if (auto && u === "day" && a <= 1) return ["yesterday", "today", "tomorrow"][n + 1]; const t = a + " " + u + (a === 1 ? "" : "s"); return past ? t + " ago" : "in " + t; }
  }
  G.Intl = {
    NumberFormat, DateTimeFormat, RelativeTimeFormat,
    PluralRules: class PluralRules { constructor(l, o = {}) { this.l = loc(l); this.o = o; } select(n) { if (this.o.type === "ordinal" && !de(this.l)) { const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? "one" : a === 2 && b !== 12 ? "two" : a === 3 && b !== 13 ? "few" : "other"; } return n === 1 ? "one" : "other"; } resolvedOptions() { return { locale: this.l }; } },
    Collator: class Collator { constructor(l, o = {}) { this.o = o; this.compare = (a, b) => o.numeric && !isNaN(a) && !isNaN(b) ? a - b : String(a).localeCompare(String(b)); } resolvedOptions() { return { locale: "de-DE" }; } },
    ListFormat: class ListFormat { constructor(l, o = {}) { this.l = loc(l); this.o = o; } format(x) { x = [...x]; const w = this.o.type === "disjunction" ? de(this.l) ? " oder " : " or " : de(this.l) ? " und " : " and "; return x.length < 2 ? x.join("") : x.slice(0, -1).join(", ") + w + x.at(-1); } },
    Segmenter: class Segmenter { segment(s) { return [...s].map((segment, index) => ({ segment, index, input: s, isWordLike: /\w/.test(segment) })); } },
    DisplayNames: class DisplayNames { of(c) { return c; } },
    Locale: class Locale {
      constructor(l, o = {}) { const p = String(l).split("-u-")[0].split("-"), pick = r => p.slice(1).find(x => r.test(x)); this.language = o.language || p[0].toLowerCase(); this.script = o.script || pick(/^[a-z]{4}$/i); this.region = o.region || pick(/^([a-z]{2}|\d{3})$/i)?.toUpperCase(); for (const k of ["calendar", "hourCycle", "numberingSystem", "numeric", "collation"]) this[k] = o[k]; this.baseName = [this.language, this.script, this.region].filter(Boolean).join("-"); }
      toString() { return this.baseName; } minimize() { return new Intl.Locale(this.language); }
      maximize() { const l = this.language, s = { ja: "Jpan", zh: this.region === "TW" || this.region === "HK" ? "Hant" : "Hans", ko: "Kore", ru: "Cyrl", uk: "Cyrl", bg: "Cyrl", el: "Grek", ar: "Arab", fa: "Arab", ur: "Arab", he: "Hebr", hi: "Deva", th: "Thai" }[l] || "Latn", r = { en: "US", ja: "JP", zh: s === "Hant" ? "TW" : "CN", ko: "KR", uk: "UA", el: "GR", ar: "EG", fa: "IR", ur: "PK", he: "IL", hi: "IN", cs: "CZ", da: "DK", sv: "SE", pt: "BR" }[l] || l.toUpperCase(); return new Intl.Locale(l, { script: this.script || s, region: this.region || r }); }
      get textInfo() { return this.getTextInfo(); } getTextInfo() { return { direction: ["ar", "fa", "he", "ur"].includes(this.language) ? "rtl" : "ltr" }; } getWeekInfo() { const us = this.region === "US"; return { firstDay: us ? 7 : 1, weekend: [6, 7], minimalDays: us ? 1 : 4 }; } get weekInfo() { return this.getWeekInfo(); }
    },
    getCanonicalLocales: l => l === undefined ? [] : [].concat(l), supportedValuesOf: () => [],
  };
  for (const C of [NumberFormat, DateTimeFormat, RelativeTimeFormat, Intl.PluralRules, Intl.Collator, Intl.ListFormat]) C.supportedLocalesOf = l => [].concat(l);
  // Beide gelten auch ohne `new`.
  for (const n of ["NumberFormat", "DateTimeFormat", "Collator"]) { const C = Intl[n], F = function (l, o) { return new C(l, o); }; F.prototype = C.prototype; F.supportedLocalesOf = C.supportedLocalesOf; Object.defineProperty(F, "name", { value: n }); Intl[n] = F; }
  def(Number.prototype, { toLocaleString(l, o) { return new NumberFormat(l, o).format(this); } });
  def(Date.prototype, {
    toLocaleDateString(l, o) { return isNaN(this) ? "Invalid Date" : new DateTimeFormat(l, o).format(this); },
    toLocaleTimeString(l, o) { return isNaN(this) ? "Invalid Date" : new DateTimeFormat(l, o && (o.hour || o.minute || o.second || o.timeStyle) ? o : { ...o, hour: "numeric", minute: "2-digit", second: "2-digit" }).format(this); },
    toLocaleString(l, o) { return isNaN(this) ? "Invalid Date" : new DateTimeFormat(l, o && ["weekday", "year", "month", "day", "hour", "minute", "second", "dateStyle", "timeStyle"].some(k => o[k]) ? o : { ...o, year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "2-digit", second: "2-digit" }).format(this); },
    getYear() { return this.getFullYear() - 1900; },
    [Symbol.toPrimitive](h) { return h === "number" ? this.getTime() : this.toString(); },
  });
  const slot = (o, k) => { for (; o != null; o = Object.getPrototypeOf(o)) { const d = Object.getOwnPropertyDescriptor(o, k); if (d) return d; } };
  for (const [n, f] of Object.entries({
    __lookupGetter__(k) { return slot(Object(this), k)?.get; },
    __lookupSetter__(k) { return slot(Object(this), k)?.set; },
    __defineGetter__(k, f) { Object.defineProperty(this, k, { get: f, configurable: true, enumerable: true }); },
    __defineSetter__(k, f) { Object.defineProperty(this, k, { set: f, configurable: true, enumerable: true }); },
  })) Object.defineProperty(Object.prototype, n, { value: f, writable: true, configurable: true });
})();
