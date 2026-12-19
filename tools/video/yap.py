"""Filmi üretir: seslendirme → karışım → kareler → MP4. Windows, Chrome, Python (playwright, numpy, scipy, Pillow) gerekir.

    python yap.py <çalışma klasörü> [--dil tr,en] [--kare 1.5,7.2 ...] [--cikti ../../site/media]

--kare yalnız o saniyelerin resimlerini çalışma klasörüne yazar (deneme). --onizleme, README'deki kısa sessiz
önizlemeyi (assets/readme/film.webp) ve sitenin paylaşım resmini (site/media/og.jpg) var olan karışımdan üretir.
"""
import argparse
import base64
import functools
import http.server
import io
import json
import pathlib
import socketserver
import subprocess
import threading

from PIL import Image
from playwright.sync_api import sync_playwright

BURASI = pathlib.Path(__file__).parent


class Sunucu(http.server.SimpleHTTPRequestHandler):
    """Yalnız bu bilgisayardan: /ses çalışma klasörü, gerisi bu klasör."""

    ses = None

    def translate_path(self, path):
        if path.startswith("/ses/"):
            return str(self.ses / pathlib.PurePosixPath(path).name)
        return super().translate_path(path)

    def log_message(self, *a):
        pass


def main():
    p = argparse.ArgumentParser()
    p.add_argument("calisma", type=pathlib.Path)
    p.add_argument("--dil", default="tr,en")
    p.add_argument("--kare")
    p.add_argument("--onizleme", action="store_true")
    p.add_argument("--hiz", type=int, default=2_600_000)
    p.add_argument("--cikti", type=pathlib.Path, default=BURASI / "../../site/media")
    a = p.parse_args()
    if not (a.kare or a.onizleme):
        subprocess.run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(BURASI / "ses.ps1"), "-Out", str(a.calisma / "ses")], check=True)
        subprocess.run(["python", str(BURASI / "ses_karis.py"), str(a.calisma / "ses"), str(a.calisma / "karisim")], check=True)
    Sunucu.ses = a.calisma / "karisim"
    socketserver.ThreadingTCPServer.daemon_threads = True
    srv = socketserver.ThreadingTCPServer(("127.0.0.1", 0), functools.partial(Sunucu, directory=str(BURASI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    with sync_playwright() as pw:
        b = pw.chromium.launch(channel="chrome", headless=True)
        for dil in a.dil.split(","):
            s = b.new_page(viewport={"width": 1920, "height": 1080})
            s.set_default_timeout(900_000)
            s.on("pageerror", lambda e: print("HATA", e))
            s.goto(f"http://127.0.0.1:{srv.server_address[1]}/film.html")
            bilgi = json.loads((Sunucu.ses / f"{dil}.json").read_text(encoding="utf-8"))

            def resim(t, ad, tur="image/jpeg"):
                veri = s.evaluate("([t, tur]) => { film.ciz(t); return film.tuval.toDataURL(tur, 0.86).split(',')[1] }", [t, tur])
                ad.write_bytes(base64.b64decode(veri))

            assert s.evaluate("(b) => film.hazirla(b)", bilgi), "yazı tipi yok"
            if a.onizleme:
                if dil != "en":
                    continue
                s.evaluate("film.sozsuz = true")

                def kare(t):
                    return Image.open(io.BytesIO(base64.b64decode(s.evaluate("(t) => { film.ciz(t); return film.tuval.toDataURL('image/png').split(',')[1] }", t)))).convert("RGB")

                bas, son, hiz = bilgi["an"]["mac"] - 0.9, bilgi["an"]["birak"] + 0.9, 12
                kareler = [kare(bas + i / hiz).resize((880, 495), Image.LANCZOS) for i in range(round((son - bas) * hiz))]
                yol = BURASI / "../../assets/readme/film.webp"
                kareler[0].save(yol, save_all=True, append_images=kareler[1:], duration=round(1000 / hiz), loop=0, quality=58, method=6)
                kare(bilgi["sure"] - 1.0).crop((0, 36, 1920, 1044)).resize((1200, 630), Image.LANCZOS).save(a.cikti / "og.jpg", quality=88)
                print("önizleme", len(kareler), "kare", yol.stat().st_size // 1024, "KB")
                continue
            if a.kare:
                for t in a.kare.split(","):
                    resim(float(t), a.calisma / f"kare-{dil}-{float(t):05.2f}.jpg")
                continue
            with s.expect_download() as inen:
                boy = s.evaluate("""async ([bilgi, hiz]) => {
                    const m = await filmiYap(bilgi, `/ses/${bilgi.dil}.wav`, hiz);
                    const k = document.createElement("a");
                    k.href = URL.createObjectURL(m);
                    k.download = "film.mp4";
                    k.click();
                    return m.size; }""", [bilgi, a.hiz])
            inen.value.save_as(a.cikti / f"ayna-{dil}.mp4")
            resim(bilgi["an"]["birak"] + 0.5, a.cikti / f"ayna-{dil}.jpg")
            print(dil, f"{boy / 1e6:.1f} MB")
        b.close()


if __name__ == "__main__":
    main()
