"""Filmi üretir: karışım → kareler → MP4. Chrome ve Python (playwright, numpy, scipy, Pillow) gerekir. Seslendirme
hazırdır (ses/*.wav); metin.json değişirse ses_yz.py ile yeniden okutulur.

    python yap.py <çalışma klasörü> [--dil tr,en] [--kare 1.5,7.2 ...] [--cikti ../../site/media]

--kare yalnız o saniyelerin resimlerini çalışma klasörüne yazar (deneme). --onizleme, README'deki kısa sessiz
önizlemeyi (assets/readme/film.webp), kapakları ve sitenin paylaşım resmini (site/media/og.jpg) var olan karışımdan üretir.
"""
import argparse
import base64
import functools
import http.server
import io
import json
import pathlib
import shutil
import socketserver
import subprocess
import sys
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


def cift_hazirla(karisim, cikti):
    """Filmdeki ses Türkçe; İngilizce ses ayrı dosya. Altyazılar iki dilde SRT."""
    an = lambda t: f"{int(t // 3600):02}:{int(t // 60 % 60):02}:{int(t % 60):02},{round(t % 1 * 1000) % 1000:03}"
    for dil in ("tr", "en"):
        b = json.loads((karisim / f"cift-{dil}.json").read_text(encoding="utf-8"))
        satir = "".join(f"{i}\n{an(x)} --> {an(y + 0.15)}\n{m}\n\n" for i, (x, y, m) in enumerate(b["soz"], 1))
        (cikti / f"altyazi-{dil}.srt").write_text(satir, encoding="utf-8", newline="\n")
    shutil.copy(karisim / "cift-en.wav", cikti / "ses-ingilizce.wav")
    shutil.copy(karisim / "cift-tr.wav", karisim / "cift.wav")
    b["dil"] = "cift"
    (karisim / "cift.json").write_text(json.dumps(b, ensure_ascii=False), encoding="utf-8")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("calisma", type=pathlib.Path)
    p.add_argument("--dil", default="tr,en")
    p.add_argument("--kare")
    p.add_argument("--onizleme", action="store_true")
    p.add_argument("--cift", type=pathlib.Path, help="YouTube için iki sesli sürüm bu klasöre: film, öbür ses, altyazılar, kapak")
    p.add_argument("--hiz", type=int, help="bit/sn; site 2,6 milyon, YouTube 8 milyon")
    p.add_argument("--cikti", type=pathlib.Path, default=BURASI / "../../site/media")
    a = p.parse_args()
    if a.cift:
        a.cift.mkdir(parents=True, exist_ok=True)
        subprocess.run([sys.executable, str(BURASI / "ses_karis.py"), str(BURASI / "ses"), str(a.calisma / "karisim"), "--cift"], check=True)
        cift_hazirla(a.calisma / "karisim", a.cift)
        a.dil, a.cikti, a.hiz = "cift", a.cift, a.hiz or 8_000_000
    elif not (a.kare or a.onizleme):
        subprocess.run([sys.executable, str(BURASI / "ses_karis.py"), str(BURASI / "ses"), str(a.calisma / "karisim"), "--dil", a.dil], check=True)
    a.hiz = a.hiz or 2_600_000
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

            s.evaluate("(x) => { film.sozsuz = x }", bool(a.cift))

            def resim(t, ad, tur="image/jpeg"):
                veri = s.evaluate("([t, tur]) => { film.ciz(t); return film.tuval.toDataURL(tur, 0.86).split(',')[1] }", [t, tur])
                ad.write_bytes(base64.b64decode(veri))

            assert s.evaluate("(b) => film.hazirla(b)", bilgi), "yazı tipi yok"
            if a.onizleme:
                s.evaluate("film.sozsuz = true")
                resim(bilgi["an"]["birak"] + 0.5, a.cikti / f"ayna-{dil}.jpg")
                if dil != "en":
                    continue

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
            s.evaluate("film.sozsuz = true")  # kapakta altyazı olmaz
            resim(bilgi["sahne"][1] - 0.15 if a.cift else bilgi["an"]["birak"] + 0.5, a.cikti / f"ayna-{dil}.jpg")
            print(dil, f"{boy / 1e6:.1f} MB")
        b.close()


if __name__ == "__main__":
    main()
