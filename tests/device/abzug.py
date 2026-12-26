"""Macht aus dem Protokoll einer Seite einen Abzug zum Nachstellen: abzug.py protokoll.txt adresse aus.html

Skripte fallen weg, verlinkte Stylesheets stehen im Abzug."""
import html, re, sys, urllib.parse, urllib.request

log, base, out = sys.argv[1:4]
text = open(log, encoding="utf-8", errors="replace").read()
page = text.split("> ABZUG", 1)[1] if "> ABZUG" in text else ""
page = re.sub(r"gezeichnet in [\d.]+ ms, Takt [\d.]+ ms\n", "", page)
# Die Skripte für sich: Adresse oder Anfang des Inhalts
with open(re.sub(r"\.html$", "", out) + ".skripte.txt", "w", encoding="utf-8") as f:
    for tag, body in re.findall(r"(<script\b[^>]*>)(.*?)</script>", page, flags=re.S):
        f.write(f"{tag[:400]} {len(body)} {body[:3000]}\n\n")
page = re.sub(r"<script\b.*?</script>", "", page, flags=re.S)


def sheet(m):
    tag = m.group(0)
    href = re.search(r'href="([^"]+)"', tag)
    if "stylesheet" not in tag or not href:
        return ""
    url = urllib.parse.urljoin(base, html.unescape(href.group(1)))
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/140.0.0.0 Oxide/1.0"})
        return "<style>" + urllib.request.urlopen(req, timeout=8).read().decode("utf-8", "replace") + "</style>"
    except Exception as e:
        return f"<!-- {url}: {e} -->"


open(out, "w", encoding="utf-8").write("<!doctype html>" + re.sub(r"<link\b[^>]*>", sheet, page))
