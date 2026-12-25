"""Testseite für echte Geräte: meldet, welche Werbung durchkam. Ergebnisse landen in results.txt.

Aufrufen über http://localtest.me (zeigt auf 127.0.0.1): localhost nehmen die Filterlisten aus."""
import http.server, sys, urllib.parse

PAGE = """<!doctype html><html lang=de><meta name=viewport content="width=device-width,initial-scale=1,viewport-fit=cover"><title>Oxide-Testseite</title>
<style>body{margin:0;font:18px/1.6 system-ui;background:#fdf6ec;color:#2b2238}header{background:linear-gradient(120deg,#ff7a5c,#a55bff);color:#fff;padding:26px 24px 60px}
main{padding:20px 24px}p{max-width:60ch}.ad_banner,.ad-slot{background:red;height:90px}li{margin:4px 0}input{display:block;font:inherit;padding:10px;margin:8px 0}</style>
<header><h1>Oxide-Testseite</h1>Der farbige Kopf muss bis ganz oben reichen.</header>
<main><ul id=out></ul><div class="ad_banner" id=banner>WERBUNG</div><div class="ad-slot">WERBUNG</div>
<form onsubmit="return false"><input name=user autocomplete=username placeholder=Name><input type=password autocomplete=current-password placeholder=Passwort><button>Anmelden</button></form>
<a href="/zwei">Zweite Seite</a><div id=text></div></main><script>
const r={},say=(k,v)=>{r[k]=v;const l=document.createElement('li');l.textContent=k+': '+v;out.append(l)};
const load=(name,tag,src)=>new Promise(d=>{const e=document.createElement(tag);e.src=src;e.onload=()=>{say(name,'GELADEN');d()};e.onerror=()=>{say(name,'blockiert');d()};document.body.append(e)});
text.innerHTML='<p>Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua.</p>'.repeat(14);
(async()=>{say('popup',window.open('https://example.com/ad')?'GEÖFFNET':'blockiert');
await load('eigenes Bild','img','/pixel.gif');
await load('doubleclick','script','https://securepubads.g.doubleclick.net/tag/js/unbekannt-x.js');
await load('taboola','script','https://cdn.taboola.com/libtrc/test/loader.js');
await load('werbebild','img','https://ad.doubleclick.net/ddm/ad/x.gif');
await new Promise(d=>setTimeout(d,1500));
say('banner',getComputedStyle(banner).display==='none'?'ausgeblendet':'SICHTBAR');
fetch('/result?'+encodeURIComponent(JSON.stringify(r)))})()</script>"""
LOGIN = b"""<!doctype html><meta name=viewport content='width=device-width'><title>Anmeldung</title><body style='background:#eef3ff;font:20px system-ui;padding:24px'><h1>Anmeldung</h1>
<form><input name=user autocomplete=username style='font:inherit;padding:12px;display:block;margin:12px 0'><input type=password autocomplete=current-password style='font:inherit;padding:12px'></form><script>
document.querySelector('[type=password]').addEventListener('input',e=>fetch('/result?'+encodeURIComponent(JSON.stringify({ausgefuellt:[document.forms[0].user.value,e.target.value]}))))</script>"""
GIF = bytes.fromhex("47494638396101000100800000000000ffffff21f90401000000002c00000000010001000002014400 3b".replace(" ", ""))


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        kind, body = "text/html; charset=utf-8", PAGE.encode()
        if self.path.startswith("/result?"):
            with open("results.txt", "a", encoding="utf-8") as f:
                f.write(urllib.parse.unquote(self.path[8:]) + "\n")
            body = b""
        elif self.path.endswith(".gif"):
            kind, body = "image/gif", GIF
        elif self.path in ("/latest.json", "/Oxide.exe"):  # spielt GitHub für den Update-Test
            kind, body = "application/octet-stream", open(self.path[1:], "rb").read()
        elif self.path == "/login":
            body = LOGIN
        elif self.path == "/zwei":
            body = b"<!doctype html><meta name=viewport content='width=device-width'><title>Zweite Seite</title><body style='background:#0b3d2e;color:#fff;font:22px system-ui;padding:30px'><h1>Zweite Seite</h1>"
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


http.server.ThreadingHTTPServer(("0.0.0.0", int(sys.argv[1])), Handler).serve_forever()
