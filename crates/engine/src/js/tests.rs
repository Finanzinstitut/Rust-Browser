use super::*;
use crate::page::Page;
use std::time::Duration;

/// Führt ein Skript aus, erledigt alle Promises und liefert `out` als Text.
fn run(src: &str) -> String {
    let src = src.to_string();
    // Tiefe Aufrufe brauchen Platz, wie später im Browser auch.
    std::thread::Builder::new().stack_size(512 << 20).spawn(move || {
        let mut vm = Vm::new(Page::new("", 800.0, 600.0));
        vm.start(Duration::from_secs(20));
        let r = vm.eval(&format!("var out = [];\n{src}"));
        vm.run_jobs();
        if let Err(e) = r {
            return format!("Fehler: {}", vm.describe(&e));
        }
        let o = vm.eval("out.map(x => typeof x === 'string' ? x : JSON.stringify(x) ?? String(x)).join('|')").unwrap();
        vm.to_str(&o).unwrap().to_string() + &vm.errors.join("\n")
    }).unwrap().join().unwrap()
}

fn check(src: &str, want: &str) {
    assert_eq!(run(src), want, "\n{src}");
}

#[test]
fn values_and_operators() {
    check("out.push(1+2, '1'+2, 5%3, 2**10, 7/2|0, -7>>>28, 0.1+0.2, 1e21, 1/3, -0, 1e-7, 123456789012345680000)", "3|12|2|1024|3|15|0.30000000000000004|1e+21|0.3333333333333333|0|1e-7|123456789012345680000");
    check("out.push(null==undefined, null===undefined, '5'==5, NaN===NaN, typeof null, typeof (()=>1), [] + {}, +'0x1f', +' 12 ', [1,[2,3]]+'')", "true|false|true|false|object|function|[object Object]|31|12|1,2,3");
    check("let a={b:null}; out.push(a?.b?.c, a.b ?? 'x', a.z?.(), a.b||'y'); a.n??=4; a.n+=1; a.n++; out.push(a.n--, a.n, delete a.n, 'n' in a, void 0 === undefined)", "undefined|x|undefined|y|6|5|true|false|true");
    check("var i=5; out.push(i++ + ++i, i, ~i, !i, -i, `a${i}b${'c'}`); out.push((1,2,3), i>3?'j':'n')", "12|7|-8|false|-7|a7bc|3|j");
}

#[test]
fn functions_scopes_and_closures() {
    check("function f(a,b=a+1,...r){return [a,b,r.length,arguments.length]} out.push(f(1), f(1,5,6,7), f.length, f.name)", "[1,2,0,1]|[1,5,2,4]|1|f");
    check("const fs=[]; for(let i=0;i<3;i++) fs.push(()=>i); out.push(fs.map(f=>f())); var gs=[]; for(var j=0;j<3;j++) gs.push(()=>j); out.push(gs.map(f=>f()))", "[0,1,2]|[3,3,3]");
    check("out.push(h(3)); function h(n){return n<=1?1:n*h(n-1)} const c=(()=>{let n=0;return {inc:()=>++n,get n(){return n}}})(); c.inc();c.inc(); out.push(c.n)", "6|2");
    check("try{ q; let q=1 }catch(e){out.push(e.name)} try{ const k=1; k=2 }catch(e){out.push(e.name+': '+e.message)} try{undefined.x}catch(e){out.push(e.message)} try{ let o={}; o.foo.bar() }catch(e){out.push(e.message)} try{ let o={}; o.foo() }catch(e){out.push(e.message)}", "ReferenceError|TypeError: Assignment to constant variable.|Cannot read properties of undefined (reading 'x')|Cannot read properties of undefined (reading 'bar')|foo is not a function (undefined)");
    check("const o={x:1,m(){return (()=>this.x)()},f:function(){return this===undefined||this===globalThis}}; const g=o.f; out.push(o.m(), g(), o.m.call({x:9}), o.m.bind({x:7})())", "1|true|9|7");
    check("function r(){return r()} try{r()}catch(e){out.push(e.name)}", "RangeError");
}

#[test]
fn destructuring_and_spread() {
    check("const {a,b:{c=5,...d},['x'+1]:e,...rest}={a:1,b:{f:2,g:3},x1:4,y:6,z:7}; out.push(a,c,d,e,rest)", "1|5|{\"f\":2,\"g\":3}|4|{\"y\":6,\"z\":7}");
    check("let [p,,q=3,...r]=[1,2,undefined,4,5]; [p,q]=[q,p]; out.push(p,q,r); const o={}; [o.a,o['b']]=[1,2]; ({x:o.c}={x:3}); out.push(o); out.push(Math.max(...[1,5,3]), [...'häß'], {...{a:1},b:2})", "3|1|[4,5]|{\"a\":1,\"b\":2,\"c\":3}|5|[\"h\",\"ä\",\"ß\"]|{\"a\":1,\"b\":2}");
    check("for(const [k,v] of Object.entries({a:1,b:2})) out.push(k+v); for(const k in {x:1,y:2}) out.push(k); for(const [i,v] of new Map([[1,2]])) out.push(i+v)", "a1|b2|x|y|3");
}

#[test]
fn classes() {
    check("class A{ #p=1; static s=A.name+'!'; x=this.#p+1; ['k'+1]='v'; constructor(y){this.y=y} get p(){return this.#p} set p(v){this.#p=v} #m(){return 'priv'} m(){return this.#m()} static has(o){return #p in o} }
      class B extends A{ constructor(){super(5); this.z=super.m()} m(){return 'B'+super.m()} get p(){return super.p*10} }
      const b=new B; b.q=1; out.push(A.s,b.x,b.k1,b.y,b.z,b.m(),b.p,A.has(b),A.has({}),b instanceof A,Object.keys(b),B.name,typeof B)", "A!|2|v|5|priv|Bpriv|10|true|false|true|[\"x\",\"k1\",\"y\",\"z\",\"q\"]|B|function");
    check("class E extends Error{constructor(m){super(m);this.name='E'}} try{throw new E('oh')}catch(e){out.push(e instanceof E, e instanceof Error, String(e), e.message)} class L extends Array{sum(){return this.reduce((a,b)=>a+b,0)}} const l=new L; l.push(1,2,3); out.push(l.sum(), l.length, Array.isArray(l))", "true|true|E: oh|oh|6|3|true");
    check("class C{static #n=0; static{C.#n=5} static g=()=>this.#n} out.push(C.g()); const D=class{}; out.push(D.name, new D().constructor===D); class F extends C{} out.push(F.g(), Object.getPrototypeOf(F)===C)", "5|D|true|5|true");
    // So hüllt YouTube die eingebauten Klassen ein: Das eigene `prototype` muss das geerbte verdecken.
    check("class A{} function b(){return new A} b.__proto__=A; b.prototype=A.prototype; out.push(b.prototype===A.prototype, new A instanceof b, b() instanceof b)", "true|true|true");
    check("function A(){} A.prototype={x:1}; const f=(o,k,d)=>{try{Object.defineProperty(o,k,d);return 1}catch(e){return e.message}}; const g=()=>1, o={};
      out.push(f(A,'prototype',{writable:false}), f(A,'prototype',{writable:false}), f(A,'prototype',{value:1}), new A().x, f(A,'prototype',{enumerable:true}));
      out.push(f(o,'a',{get:g}), f(o,'a',{get:g}), f(o,'a',{get(){}}), f(o,'a',{value:1}), o.a, f(o,'b',{value:NaN}), f(o,'b',{value:NaN}), f(o,'b',{writable:true}))",
      "1|1|Cannot redefine property: prototype|1|Cannot redefine property: prototype|1|1|Cannot redefine property: a|Cannot redefine property: a|1|1|1|Cannot redefine property: b");
}

#[test]
fn control_flow() {
    check("a: for(let i=0;i<3;i++){ for(let j=0;j<3;j++){ if(j==1) continue a; if(i==2) break a; out.push(i+''+j) } } let n=0; do{n++; if(n==2)continue; if(n>4)break}while(true); out.push(n)", "00|10|5");
    check("function f(){ try{ return 'a' } finally { out.push('f') } } out.push(f()); function g(){ for(const x of [1,2]){ try{ continue } finally { out.push(x) } } try{ throw 1 }catch{ return 'c' } finally{ out.push('z') } } out.push(g()); function h(){try{throw 1}finally{return 2}} out.push(h())", "f|a|1|2|z|c|2");
    check("function s(x){ switch(x){ case 1: out.push('one'); case 2: out.push('two'); break; default: out.push('def'); case 9: out.push('nine') } } s(1); s(2); s(5); b: { out.push('in'); break b; out.push('nie') }", "one|two|two|def|nine|in");
    check("const it={[Symbol.iterator](){let i=0;return{next:()=>({value:i++,done:i>5}),return(){out.push('zu');return{}}}}}; for(const x of it){ if(x==2)break; out.push(x) } const [u]=it; out.push(u)", "0|1|zu|zu|0");
}

#[test]
fn generators_and_promises() {
    check("function* g(){ const x=yield 1; out.push('x'+x); try{ yield 2 }catch(e){ yield 'c'+e } return 9 } const i=g(); out.push(i.next(), i.next('A'), i.throw('E'), i.next(), i.next()); function* h(){ yield* [1,2]; const r=yield* g2(); yield r } function* g2(){ yield 3; return 4 } out.push([...h()])", "xA|{\"value\":1,\"done\":false}|{\"value\":2,\"done\":false}|{\"value\":\"cE\",\"done\":false}|{\"value\":9,\"done\":true}|{\"done\":true}|[1,2,3,4]");
    check("const w=v=>new Promise(r=>queueMicrotask(()=>r(v))); async function f(){ try{ const a=await w(1), b=await 2; out.push(a+b); await Promise.reject(new Error('x')) }catch(e){ out.push(e.message) } finally{ out.push('fin') } return 'ok' } f().then(v=>out.push(v)); Promise.all([w(1),2,w(3)]).then(v=>out.push(v)); Promise.any([Promise.reject(1),w(5)]).then(v=>out.push('any'+v)); Promise.allSettled([Promise.reject(1),1]).then(v=>out.push(v.map(x=>x.status)))", "[\"rejected\",\"fulfilled\"]|3|[1,2,3]|any5|x|fin|ok");
    check("async function* ag(){ for(let i=0;i<3;i++){ await null; yield i } } (async()=>{ for await(const x of ag()) out.push(x); for await(const y of [Promise.resolve(7),8]) out.push(y); out.push('e') })()", "0|1|2|7|8|e");
}

#[test]
fn leaving_and_with() {
    check("function* g(){ try{ yield 1; yield 2 } finally { out.push('zu') } } (()=>{ for(const x of g()) return x })(); const i=g(); i.next(); out.push(i.return(5)); class B{ *[Symbol.iterator](){ yield* [1,2] } } out.push([...new B])", "zu|zu|{\"value\":5,\"done\":true}|[1,2]");
    check("const f=new Function('o','with(o){ a=a+1; return a+b+(()=>a)() }'), o={a:1,b:2}; out.push(f(o), o.a); let s=''; for(let i=0;i<20000;i++) s+='äb'; out.push(s.length, s.slice(-3), s==='äb'.repeat(20000)); out.push('ab'.repeat(300).match(/(?:a|b){500,}?/)[0].length)", "6|2|40000|bäb|true|500");
}

#[test]
fn library() {
    check("out.push([3,1,2].sort(), [10,9,1].sort((a,b)=>a-b), [1,2,3,4].filter(x=>x%2).map(x=>x*2), [1,[2,[3]]].flat(9), [1,2,3].includes(2), [1,2,3].indexOf(9), [1,2,3,4,5].splice(1,2), [...'ab'].reverse())", "[1,2,3]|[1,9,10]|[2,6]|[1,2,3]|true|-1|[2,3]|[\"b\",\"a\"]");
    check("out.push('abc'.replace('b','[$&]'), 'aXbX'.replaceAll('X','-'), 'a1b22'.replace(/\\d+/g,m=>'<'+m+'>'), '2024-05-06'.replace(/(\\d+)-(\\d+)-(\\d+)/,'$3.$2.$1'), 'a,b;c'.split(/[,;]/), 'x'.padStart(3,'ab'), ' t '.trim()+'|'.length, 'äöü'.toUpperCase(), 'abc'.at(-1), 'abcdef'.slice(-3,-1), 'n: 5'.match(/(?<z>\\d)/).groups.z)", "a[b]c|a-b-|a<1>b<22>|06.05.2024|[\"a\",\"b\",\"c\"]|abx|t1|ÄÖÜ|c|de|5");
    check("out.push(JSON.stringify({a:[1,{b:2}],c:undefined,d:null,e:'\\n\"',f:new Date(0)}), JSON.stringify([1,{a:2}],null,2), JSON.parse('{\"a\":[1,2,{\"b\":\"\\\\u00e4\"}]}').a[2].b); try{JSON.parse('{a}')}catch(e){out.push(e.name)}", "{\"a\":[1,{\"b\":2}],\"d\":null,\"e\":\"\\n\\\"\",\"f\":\"1970-01-01T00:00:00.000Z\"}|[\n  1,\n  {\n    \"a\": 2\n  }\n]|ä|SyntaxError");
    check("const d=new Date(Date.UTC(2024,1,29,12,30)); out.push(d.toISOString(), d.getUTCDay(), new Date('2024-02-30T00:00:00Z').getTime(), Date.parse('Tue, 15 Nov 1994 08:12:31 GMT'), d.toLocaleDateString('de-DE',{timeZone:'UTC',day:'numeric',month:'long',year:'numeric'}), (1234567.891).toLocaleString('de-DE'), new Intl.NumberFormat('de-DE',{style:'currency',currency:'EUR'}).format(9.5), (1.005).toFixed(2), (25).toString(2), (0.000001234).toString(), parseInt('12px'), parseFloat('3.5e2x'))", "2024-02-29T12:30:00.000Z|4|1709251200000|784887151000|29. Februar 2024|1.234.567,891|9,50 €|1.00|11001|0.000001234|12|350");
    check("const m=new Map([['a',1]]); m.set('b',2).delete('a'); const s=new Set([1,1,2]); out.push([...m], s.size, [...s].length, new WeakMap([[m,1]]).get(m)); const p=new Proxy({a:1},{get:(t,k)=>k in t?t[k]:'?'+String(k),has:()=>true,set(t,k,v){t[k]=v*2;return true}}); p.z=4; out.push(p.a,p.q,'x' in p,p.z,Reflect.ownKeys(p)); out.push(Object.freeze([1]).length, Object.getOwnPropertyNames('ab')); const u=new Uint8Array([1,300,3]); out.push([...u], new Float32Array(2).length, u.subarray(1).length)", "[[\"b\",2]]|2|2|1|1|?q|true|8|[\"a\",\"z\"]|1|[\"0\",\"1\"]|[1,44,3]|2|2");
    check("out.push(/(a+)+b/.test('aaaaaaaaaaaaaaaaaaaaab'), /^(?:(?=x)x|y(?!z))+$/.test('xyx'), 'aBc'.match(/b/i).index, [...'a1b2'.matchAll(/[a-z](\\d)/g)].map(m=>m[1]), /(?<=\\$)\\d+/.exec('$42')[0], /\\bfoo\\b/.test('a foo b'), /\\p{L}+/u.exec('12äb')[0], /(.)\\1/.exec('abccd')[0], /a{2,3}?/.exec('aaaa')[0], /[^\\]]+/.exec(']ab]')[0], '😀x'.length, [...'😀x'].length)", "true|true|1|[\"1\",\"2\"]|42|true|äb|cc|aa|ab|3|2");
}
