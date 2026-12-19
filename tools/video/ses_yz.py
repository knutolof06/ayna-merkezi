"""metin.json'u bu bilgisayarda çalışan açık modelle (Chatterbox Multilingual, MIT) seslendirir; metin dışarı gitmez.

    <ayna-ses>/python/python.exe ses_yz.py <ayna-ses klasörü> <çıktı klasörü> [--dil tr,en] [--okuma 10] [--satir 3,4]

Her cümle birkaç kez okunur. Whisper (Apache-2.0) okumaları geri yazar; metni eksiksiz söyleyen, hızı düzgün ve
kaydı temiz olan seçilir. Bütün okumalar <çıktı>/hepsi altında kalır, puanları puan.json'dadır.
"""
import argparse
import json
import pathlib
import re
import unicodedata

import numpy as np
import soundfile as sf
import torch
import torchaudio.functional as F

BURASI = pathlib.Path(__file__).parent
# (duygu, yönlendirme, sıcaklık): sakin ve doğal okumalar.
AYARLAR = [(0.5, 0.5, 0.7), (0.5, 0.3, 0.7), (0.55, 0.5, 0.8), (0.5, 0.3, 0.6), (0.6, 0.4, 0.75), (0.45, 0.5, 0.6),
           (0.5, 0.2, 0.7), (0.6, 0.3, 0.8), (0.5, 0.4, 0.65), (0.55, 0.25, 0.7)]


def duz(m):
    m = unicodedata.normalize("NFC", m.replace("İ", "i").replace("I", "ı").lower()).replace("ı", "i")
    return re.sub(r"[^\w]+", "", m)


def ortak(m):
    """Aynı sesin farklı yazımları hata sayılmaz."""
    m = duz(m)
    for a, b in (("mek", "mac"), ("mak", "mac"), ("githab", "github"), ("aina", "ayna"), ("ina", "ayna") if m.startswith("ina") else ("\0", "")):
        m = m.replace(a, b)
    return m


def uzaklik(a, b):
    o = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        y = [i]
        for j, z in enumerate(b, 1):
            y.append(min(o[j] + 1, y[-1] + 1, o[j - 1] + (x != z)))
        o = y
    return o[-1] / max(1, len(a))


def perde(a, hz):
    """Konuşmanın orta perdesi (Hz)."""
    n, cikti = int(0.04 * hz), []
    for i in range(0, len(a) - n, n // 2):
        x = a[i:i + n] - a[i:i + n].mean()
        if np.sqrt((x * x).mean()) < 0.02:
            continue
        r = np.correlate(x, x, "full")[n - 1:]
        alt, ust = int(hz / 350), int(hz / 65)
        k = alt + int(r[alt:ust].argmax())
        if r[k] > 0.5 * r[0]:
            cikti.append(hz / k)
    return float(np.median(cikti)) if cikti else 0.0


def main():
    p = argparse.ArgumentParser()
    p.add_argument("model", type=pathlib.Path)
    p.add_argument("cikti", type=pathlib.Path)
    p.add_argument("--dil", default="tr,en")
    p.add_argument("--okuma", type=int, default=len(AYARLAR))
    p.add_argument("--satir", help="yalnız bu cümleler, ör. 3,4")
    a = p.parse_args()
    satirlar = [int(x) for x in a.satir.split(",")] if a.satir else range(7)
    (a.cikti / "hepsi").mkdir(parents=True, exist_ok=True)
    metin = json.loads((BURASI / "metin.json").read_text(encoding="utf-8"))

    from chatterbox.mtl_tts import ChatterboxMultilingualTTS
    tts = ChatterboxMultilingualTTS.from_local(a.model / "model", "cuda")
    kayitlar = []
    for dil in a.dil.split(","):
        # Bütün cümleler aynı konuşmacıdan: örnek, modelin kendi ürettiği temiz bir okuma.
        tts.prepare_conditionals(str(a.model / f"ornek-{dil}.wav"))
        for i in satirlar:
            m = metin[dil][i]
            # Yabancı adlar modelin doğru okuyacağı biçimde verilir; altyazı metin.json'daki gibi kalır.
            m = metin.get("okunus", {}).get(dil, {}).get(str(i), m)
            for k, (duygu, yon, isi) in enumerate(AYARLAR[: a.okuma]):
                torch.manual_seed(7000 + 1000 * i + k)
                ses = tts.generate(m, language_id=dil, exaggeration=duygu, cfg_weight=yon, temperature=isi)[0].cpu().numpy()
                yol = a.cikti / "hepsi" / f"{dil}{i}-{k}.wav"
                sf.write(yol, ses, tts.sr, subtype="PCM_16")
                kayitlar.append({"dil": dil, "i": i, "k": k, "yol": str(yol), "sn": len(ses) / tts.sr})
            print(dil, i, "okundu", flush=True)
    hz = tts.sr
    del tts
    torch.cuda.empty_cache()

    from transformers import WhisperForConditionalGeneration, WhisperProcessor
    isl = WhisperProcessor.from_pretrained(a.model / "whisper")
    w = WhisperForConditionalGeneration.from_pretrained(a.model / "whisper", torch_dtype=torch.float16).to("cuda").eval()
    for r in kayitlar:
        ses, _ = sf.read(r["yol"], dtype="float32")
        x = isl(F.resample(torch.from_numpy(ses), hz, 16000).numpy(), sampling_rate=16000, return_tensors="pt").input_features.to("cuda", torch.float16)
        with torch.inference_mode():
            y = w.generate(x, language=r["dil"], task="transcribe", return_dict_in_generate=True, output_scores=True)
        r["duyulan"] = isl.batch_decode(y.sequences, skip_special_tokens=True)[0].strip()
        olasilik = w.compute_transition_scores(y.sequences, y.scores, normalize_logits=True)[0]
        r["guven"] = float(olasilik[torch.isfinite(olasilik)].mean())
        r["hata"] = uzaklik(ortak(metin[r["dil"]][r["i"]]), ortak(r["duyulan"]))
        sesli = np.where(np.abs(ses) > 0.02 * np.abs(ses).max())[0]
        r["konusma"] = float((sesli[-1] - sesli[0]) / hz)
        r["perde"] = perde(ses, hz)
        r["hiz"] = len(duz(metin[r["dil"]][r["i"]])) / r["konusma"]
    for dil in a.dil.split(","):
        orta = np.percentile([r["hiz"] for r in kayitlar if r["dil"] == dil], 70)
        ton = perde(*sf.read(a.model / f"ornek-{dil}.wav"))
        for i in satirlar:
            grup = [r for r in kayitlar if r["dil"] == dil and r["i"] == i]
            for r in grup:
                r["puan"] = 10 * r["hata"] - r["guven"] + 1.5 * abs(np.log(r["hiz"] / orta)) + 2.5 * abs(np.log2(max(r["perde"], 1) / ton))
            en = min(grup, key=lambda r: r["puan"])
            (a.cikti / f"{dil}{i}.wav").write_bytes(pathlib.Path(en["yol"]).read_bytes())
            print(f"{dil}{i}: okuma {en['k']}, hata %{100 * en['hata']:.0f}, güven {en['guven']:.2f}, {en['konusma']:.1f} sn, {en['perde']:.0f} Hz, duyulan: {en['duyulan']}")
    (a.cikti / "puan.json").write_text(json.dumps(kayitlar, ensure_ascii=False, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
