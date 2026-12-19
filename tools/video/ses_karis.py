"""Seslendirme, müzik ve efektleri tek WAV'da birleştirir; sahne zamanlarını film.js için yazar.

    python ses_karis.py <ses klasörü> <çıktı klasörü>

Müzik burada hesaplanır (örnek kullanılmaz): solda bir ezgi, sağda onun aynadaki tersi.
"""
import json
import pathlib
import sys
import wave

import numpy as np
from scipy.signal import butter, fftconvolve, resample_poly, sosfilt

HZ = 48000
SURE = 30.0
rng = np.random.default_rng(4)


def oku(yol):
    with wave.open(str(yol)) as w:
        a = np.frombuffer(w.readframes(-1), np.int16).astype(np.float64) / 32768
        hz = w.getframerate()
    ses = np.where(np.abs(a) > 0.008)[0]
    a = a[max(0, ses[0] - hz // 50): ses[-1] + hz // 8]
    a = resample_poly(a, HZ, hz)
    a = sosfilt(butter(2, 85, "highpass", fs=HZ, output="sos"), a)
    # Yumuşak sıkıştırma: sessiz heceler de duyulsun.
    zarf = np.sqrt(np.maximum(sosfilt(butter(1, 12, fs=HZ, output="sos"), a * a), 1e-9))
    a = a * (0.12 / np.maximum(zarf, 0.03)) ** 0.45
    return a * 0.145 / np.sqrt(np.mean(a * a))


def zamanla(sesler):
    """Cümlelerin başlangıcı: sabit baş ve son payı, kalan boşluk eşit."""
    bas, son = 0.7, 2.1
    bosluk = (SURE - bas - son - sum(len(s) for s in sesler) / HZ) / (len(sesler) - 1)
    assert bosluk > 0.12, f"metin uzun: {bosluk:.2f} sn boşluk"
    t, yer = bas, []
    for s in sesler:
        yer.append(round(t, 3))
        t += len(s) / HZ + bosluk
    return yer, bosluk


def ekle(hat, t, ses, sol=1.0, sag=1.0):
    i = int(t * HZ)
    n = min(len(ses), hat.shape[1] - i)
    if n > 0 and i >= 0:
        hat[0, i:i + n] += ses[:n] * sol
        hat[1, i:i + n] += ses[:n] * sag


def cam(f, sure=2.2):
    t = np.arange(int(sure * HZ)) / HZ
    return sum(g * np.sin(2 * np.pi * f * k * t) * np.exp(-t * h) for k, g, h in [(1, 1, 2.4), (2.01, 0.35, 4.2), (5.4, 0.12, 9)]) * np.minimum(1, t / 0.004)


def muzik():
    n = int(SURE * HZ)
    t = np.arange(n) / HZ
    ped, cinlama = np.zeros((2, n)), np.zeros((2, n))
    nota = lambda m: 440 * 2 ** ((m - 69) / 12)
    akor = [[38, 57, 60, 65], [34, 58, 62, 65], [41, 57, 60, 64], [36, 55, 60, 64], [38, 57, 62, 65]]
    olcu = SURE / len(akor)
    for i, notalar in enumerate(akor):
        zarf = np.clip((t - i * olcu + 0.8) / 1.6, 0, 1) * np.clip(((i + 1) * olcu + 0.8 - t) / 1.6, 0, 1)
        for j, m in enumerate(notalar):
            for kanal, ayar in ((0, 0.9985), (1, 1.0015)):
                faz = 2 * np.pi * nota(m) * ayar * t + j
                ped[kanal] += zarf * (np.sin(faz) + 0.35 * np.sin(2 * faz) + 0.12 * np.sin(3 * faz)) * (0.5 if j == 0 else 0.22)
        # Ezgi solda; sağda 62'nin çevresinde katlanmış yansıması.
        for k, adim in enumerate([0, 7, 12, 7, 15, 12, 7, 3]):
            an = i * olcu + k * olcu / 8
            if an < 1.2 or an > SURE - 1.6:
                continue
            ekle(cinlama, an, cam(nota(74 + adim)) * 0.05, 1, 0.25)
            ekle(cinlama, an + olcu / 16, cam(nota(74 - adim + 12)) * 0.032, 0.25, 1)
    ped = sosfilt(butter(2, 900, fs=HZ, output="sos"), ped) * 0.075
    oda_t = np.arange(int(1.6 * HZ)) / HZ
    for kanal in (0, 1):
        yanki = rng.standard_normal(len(oda_t)) * np.exp(-oda_t * 4.2)
        yanki /= np.sqrt(np.sum(yanki ** 2))
        cinlama[kanal] += 0.55 * fftconvolve(cinlama[kanal], yanki)[:n]
    return (ped + cinlama) * np.minimum(1, t / 1.0) * np.clip((SURE - t) / 1.8, 0, 1)


def tik():
    t = np.arange(int(0.05 * HZ)) / HZ
    return (np.sin(2 * np.pi * 1900 * t) + 0.5 * rng.standard_normal(len(t))) * np.exp(-t * 170) * 0.16


def esinti(sure=0.7):
    t = np.arange(int(sure * HZ)) / HZ
    g = rng.standard_normal(len(t))
    g = sosfilt(butter(2, [350, 2600], "bandpass", fs=HZ, output="sos"), g)
    return g * np.sin(np.pi * t / sure) ** 2 * 0.13


def kur(dil, girdi, cikti):
    sesler = [oku(girdi / f"{dil}{i}.wav") for i in range(7)]
    yer, bosluk = zamanla(sesler)
    n = int(SURE * HZ)
    soz = np.zeros((2, n))
    for t, s in zip(yer, sesler):
        ekle(soz, t, s)
    # Sahneler cümleden az önce başlar.
    sahne = [0.0] + [round(t - min(0.3, bosluk * 0.6), 3) for t in yer[1:]]
    son = sahne + [SURE]
    an = lambda i, oran: sahne[i] + (son[i + 1] - sahne[i]) * oran
    tiklar = {"mac": an(2, 0.52), "kopya": an(3, 0.40), "yapistir": an(3, 0.58), "birak": an(3, 0.93), "pc": an(4, 0.20), "rdp": an(4, 0.56), "kod": an(5, 0.62)}
    efekt = np.zeros((2, n))
    for t in tiklar.values():
        ekle(efekt, t, tik())
    for t in [sahne[1], tiklar["mac"], tiklar["pc"], tiklar["rdp"], sahne[5], sahne[6]]:
        ekle(efekt, t - 0.1, esinti(), 0.8, 1)
    ekle(efekt, tiklar["kod"], cam(1174.7) * 0.07)
    ekle(efekt, sahne[6] + 0.3, cam(587.3, 3) * 0.1)
    # Söz varken müzik kısılır.
    zarf = sosfilt(butter(1, 3, fs=HZ, output="sos"), (np.abs(soz[0]) > 0.01).astype(float))
    hat = soz + (muzik() * (1 - 0.5 * np.clip(zarf, 0, 1)) + efekt)
    hat = np.tanh(hat * 1.15) / 1.15
    hat *= 0.89 / np.abs(hat).max()
    with wave.open(str(cikti / f"{dil}.wav"), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(HZ)
        w.writeframes((hat.T * 32767).astype("<i2").tobytes())
    metin = json.loads((pathlib.Path(__file__).parent / "metin.json").read_text(encoding="utf-8"))[dil]
    bilgi = {"dil": dil, "sure": SURE, "sahne": sahne, "soz": [[t, round(t + len(s) / HZ, 3), m] for t, s, m in zip(yer, sesler, metin)], "an": {k: round(v, 3) for k, v in tiklar.items()}}
    (cikti / f"{dil}.json").write_text(json.dumps(bilgi, ensure_ascii=False), encoding="utf-8")
    print(dil, "boşluk", round(bosluk, 2), "sahneler", sahne)


if __name__ == "__main__":
    girdi, cikti = map(pathlib.Path, sys.argv[1:3])
    cikti.mkdir(parents=True, exist_ok=True)
    for dil in ("tr", "en"):
        kur(dil, girdi, cikti)
