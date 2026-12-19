"""Seslendirme, müzik ve efektleri tek WAV'da birleştirir; sahne zamanlarını film.js için yazar.

    python ses_karis.py <ses klasörü> <çıktı klasörü> [--dil tr,en] [--cift]

Müzik ve efektler burada hesaplanır (hazır örnek kullanılmaz, telif yok). 96 vuruş/dk: bir ölçü 2,5 sn, film tam 12
ölçü. Sahneler müziğin sekizliklerine oturur. Yüksekliği yayın standardına göre ayarlanır (BS.1770, -15 LUFS).

--cift: tek görüntüye iki dil (YouTube'un çoklu ses kanalı). Zamanlama ortaktır, her cümleye uzun olanı kadar yer
verilir; cift-tr.wav, cift-en.wav ve cift.json yazılır.
"""
import argparse
import json
import pathlib
import wave

import numpy as np
from scipy.signal import butter, fftconvolve, resample_poly, sosfilt, sosfiltfilt

HZ = 48000
SURE = 30.0
N = int(SURE * HZ)
VURUS = 0.625
OLCU = 4 * VURUS
rng = np.random.default_rng(11)


# ---------------------------------------------------------------- Araçlar
def sos(tur, f, derece=2):
    return butter(derece, f, tur, fs=HZ, output="sos")


def suz(a, tur, f, derece=2):
    return sosfilt(sos(tur, f, derece), a)


def db(x):
    return 10 ** (x / 20)


def saniye(s):
    return np.arange(int(s * HZ)) / HZ


def ekle(hat, t, ses, pan=0.0, guc=1.0):
    """Tek ya da çift kanallı sesi `t` anına koyar; pan -1 sol, 1 sağ (eşit güç)."""
    i = int(round(t * HZ))
    if ses.ndim == 1:
        a = (pan + 1) * np.pi / 4
        ses = np.stack([ses * np.cos(a), ses * np.sin(a)]) * np.sqrt(2)
    bas, n = max(0, -i), min(ses.shape[1], N - i)
    if n > bas:
        hat[:, i + bas:i + n] += ses[:, bas:n] * guc


def yanki_odasi(sure, on_gecikme, koyuluk):
    """Çift kanallı, gittikçe koyulaşan yapay oda."""
    t = saniye(sure)
    cikti = []
    for _ in range(2):
        g = rng.standard_normal(len(t))
        tiz = suz(g, "highpass", koyuluk) * np.exp(-t * 11 / sure)
        pes = suz(g, "lowpass", koyuluk) * np.exp(-t * 6.2 / sure)
        h = suz(tiz * 0.55 + pes, "highpass", 180)
        h *= np.minimum(1, t / 0.012)
        h = np.concatenate([np.zeros(int(on_gecikme * HZ)), h])
        cikti.append(h / np.sqrt(np.sum(h ** 2)))
    return np.stack(cikti)


def odaya(hat, oda):
    return np.stack([fftconvolve(hat[k], oda[k])[:hat.shape[1]] for k in (0, 1)])


def lufs(a):
    """BS.1770 bütünleşik yükseklik (48 kHz)."""
    k1 = np.array([[1.53512485958697, -2.69169618940638, 1.19839281085285, 1, -1.69065929318241, 0.73248077421585]])
    k2 = np.array([[1, -2, 1, 1, -1.99004745483398, 0.99007225036621]])
    a = np.atleast_2d(a)
    guc = sum(sosfilt(k2, sosfilt(k1, k)) ** 2 for k in a)
    b = int(0.4 * HZ)
    c = np.concatenate([[0], np.cumsum(guc)])
    i = np.arange(0, len(guc) - b, b // 4)
    z = (c[i + b] - c[i]) / b
    l = -0.691 + 10 * np.log10(np.maximum(z, 1e-12))
    z = z[l > -70]
    esik = -0.691 + 10 * np.log10(z.mean()) - 10
    return -0.691 + 10 * np.log10(z[-0.691 + 10 * np.log10(z) > esik].mean())


def izle(a, vurus, birakis):
    """Seviye izleyici (zarf): hızlı yükselir, yavaş iner. 1 ms adımlarla."""
    adim = HZ // 1000
    k = np.abs(a[: len(a) // adim * adim]).reshape(-1, adim).max(1)
    y, v, b = np.zeros_like(k), np.exp(-1 / vurus), np.exp(-1 / birakis)
    son = 0.0
    for i, x in enumerate(k):
        son = x + (son - x) * (v if x > son else b)
        y[i] = son
    return np.interp(np.arange(len(a)), np.arange(len(y)) * adim + adim / 2, y)


def sikistir(a, esik, oran, vurus=6, birakis=110):
    seviye = 20 * np.log10(np.maximum(izle(a, vurus, birakis), 1e-6))
    return a * db(-np.maximum(0, seviye - esik) * (1 - 1 / oran))


def bant(a, f, q, kazanc):
    """Tepe eşitleyici."""
    w, g = 2 * np.pi * f / HZ, db(kazanc / 2)
    s = np.sin(w) / (2 * q)
    p = np.array([1 + s * g, -2 * np.cos(w), 1 - s * g, 1 + s / g, -2 * np.cos(w), 1 - s / g])
    return sosfilt((p / p[3])[None], a)


# ---------------------------------------------------------------- Seslendirme
def oku(yol):
    with wave.open(str(yol)) as w:
        a = np.frombuffer(w.readframes(-1), np.int16).astype(np.float64) / 32768
        if w.getnchannels() == 2:
            a = a.reshape(-1, 2).mean(1)
        hz = w.getframerate()
    a = resample_poly(a, HZ // np.gcd(HZ, hz), hz // np.gcd(HZ, hz))
    ses = np.where(izle(a, 2, 30) > 0.012 * np.abs(a).max() / 0.5)[0]
    a = a[max(0, ses[0] - HZ // 40): ses[-1] + HZ // 12]
    a[: HZ // 100] *= np.linspace(0, 1, HZ // 100)
    a[-HZ // 16:] *= np.linspace(1, 0, HZ // 16) ** 1.5
    return a


def sikla(a, en_cok=0.24):
    """Cümle içindeki uzun sessizlikleri kısaltır; konuşmanın hızı değişmez."""
    sessiz = izle(a, 1, 25) < 0.03 * np.abs(a).max()
    sinir = np.flatnonzero(np.diff(np.concatenate([[0], sessiz.astype(int), [0]])))
    kalan, son, g = [], 0, HZ // 100
    for b, e in zip(sinir[::2], sinir[1::2]):
        fazla = (e - b) - int(en_cok * HZ)
        if fazla <= 0 or b == 0 or e == len(a):
            continue
        kes = b + (e - b - fazla) // 2
        kalan.append(a[son:kes])
        son = kes + fazla
    kalan.append(a[son:])
    cikti = kalan[0]
    for k in kalan[1:]:
        x = np.linspace(0, 1, g)
        cikti = np.concatenate([cikti[:-g], cikti[-g:] * (1 - x) + k[:g] * x, k[g:]])
    return cikti


def stuyo(a):
    """Konuşma zinciri: temizlik, ton, ıslık giderme, iki kademe sıkıştırma."""
    a = suz(a, "highpass", 75)
    a = a / np.abs(a).max() * db(-6)
    a = bant(a, 150, 0.9, 1.5)
    a = bant(a, 330, 1.1, -2.0)
    a = bant(a, 3300, 0.8, 1.8)
    # "s" sesleri yalnız fazla olduğunda kısılır.
    s = sosfiltfilt(sos("bandpass", [5200, 9500]), a)
    a = a - s * (1 - 1 / np.maximum(1, izle(s, 2, 40) / db(-27)))
    a = sikistir(a, -20, 2.2, 10, 160)
    a = sikistir(a, -14, 3.5, 3, 70)
    return a * db(-17.5 - lufs(a))


def zamanla(sureler, son=1.8):
    """Cümlelerin başı: en az boşlukla, sekizliklere oturtulur; artan süre boşluklara dağıtılır."""
    izgara, bas = VURUS / 2, 0.6
    for pay in np.arange(1.2, 0.07, -0.02):
        t, yer = bas, []
        for s in sureler:
            yer.append(round(float(t), 4))
            # Sahne sekizlikte değişir, söz ondan 0,22 sn sonra girer.
            t = np.ceil((t + s + pay - 0.22) / izgara) * izgara + 0.22
        if yer[-1] + sureler[-1] <= SURE - son:
            return yer, round(float(pay), 2)
    raise SystemExit(f"metin 30 saniyeye sığmıyor: konuşma {sum(sureler):.1f} sn")


# ---------------------------------------------------------------- Müzik
def nota(m):
    return 440 * 2 ** ((m - 69) / 12)


# Karanlıktan aydınlığa: re minör çevresinde başlar, fa majörde biter. (bas, akor)
AKORLAR = [(38, [57, 60, 64, 65]), (34, [58, 62, 65, 69]), (41, [57, 60, 64, 67]), (36, [55, 60, 62, 67]),
           (38, [57, 60, 64, 65]), (34, [58, 62, 65, 69]), (41, [57, 60, 64, 67]), (36, [55, 60, 64, 67]),
           (31, [58, 62, 65, 69]), (34, [57, 62, 65, 69]), (36, [58, 62, 65, 67]), (41, [57, 60, 64, 67])]


def testere(f, n, bas_faz):
    """Bant sınırlı testere dişi (toplamalı)."""
    t = np.arange(n) / HZ
    y = np.zeros(n)
    for k in range(1, int(min(26, 7000 // f)) + 1):
        y += np.sin(2 * np.pi * f * k * t + bas_faz * k) / k
    return y


def yayli():
    """Geniş, yavaş açılan yaylı dolgu: nota başına beş hafif akortsuz ses."""
    hat = np.zeros((2, N))
    n = int((OLCU + 1.3) * HZ)
    t = np.arange(n) / HZ
    zarf = np.minimum(1, t / 0.9) ** 1.5 * np.clip((OLCU + 1.3 - t) / 1.3, 0, 1) ** 1.3
    for i, (_, akor) in enumerate(AKORLAR):
        for m in akor:
            for j, ayar in enumerate([-9, -4, 0, 5, 8]):
                ses = testere(nota(m) * 2 ** (ayar / 1200), n, rng.uniform(0, 6.28)) * zarf
                ekle(hat, i * OLCU - 0.15, ses, pan=(j - 2) * 0.42, guc=0.011)
    # Süzgeç film boyunca açılır.
    hat = suz(hat, "highpass", 170)
    koyu, acik = suz(hat, "lowpass", 520), suz(hat, "lowpass", 2300)
    a = np.interp(np.arange(N) / HZ, [0, 4, 8, 19, 21, 25, 27, 30], [0.0, 0.15, 0.45, 0.6, 0.25, 0.5, 1.0, 0.7])
    return koyu * (1 - a) + acik * a


def piyano(m, vurgu, sure=3.2):
    """Keçeli piyano: hafif uyumsuz üst tonlar, her biri kendi hızında söner; yumuşak çekiç sesi."""
    f, t = nota(m), saniye(sure)
    y = np.zeros(len(t))
    for k in range(1, 12):
        fk = f * k * np.sqrt(1 + 0.00035 * k * k)
        if fk > 9000:
            break
        y += np.sin(2 * np.pi * fk * t + rng.uniform(0, 6.28)) * np.exp(-t * (0.9 + 0.55 * k) * (f / 300) ** 0.4) * (0.62 - 0.2 * (1 - vurgu)) ** (k - 1)
    cekic = suz(rng.standard_normal(len(t)), "bandpass", [250, 1300]) * np.exp(-t * 75) * 0.22
    return (y + cekic) * np.minimum(1, t / 0.005) * np.minimum(1, (sure - t) / 0.3) * vurgu


def ezgi():
    """Solda bir motif, yarım vuruş sonra sağda aynadaki yansıması (inen aralık çıkar)."""
    hat = np.zeros((2, N))
    desen = [(0, 2, 1.0), (1, 3, 0.7), (1.5, 1, 0.6), (2.5, 2, 0.8), (3, 0, 0.55)]
    for i, (_, akor) in enumerate(AKORLAR):
        for v, k, g in desen:
            an = (i * 4 + v) * VURUS
            if an < 0.6 or an > SURE - 2.4:
                continue
            kayma = rng.normal(0, 0.006)
            ekle(hat, an + kayma, piyano(akor[k] + 12, g * rng.uniform(0.9, 1.05)), pan=-0.45, guc=0.075)
            if i >= 1:
                ekle(hat, an + VURUS / 2 + kayma, piyano(akor[3 - k] + 12, g * 0.55), pan=0.55, guc=0.06)
    ekle(hat, SURE - OLCU, sum(piyano(m, 0.9, 3) for m in (53, 60, 64, 69, 72)), guc=0.06)
    return hat


def ritim(giris, sir, bitis):
    """Yumuşak vuruş, bas ve fırça: ikinci sahnede girer, şifre sahnesinde susar, sonda döner."""
    davul, bas, firca = (np.zeros((2, N)) for _ in range(3))
    t = saniye(0.42)
    tok = np.sin(2 * np.pi * (46 * t + 60 * (1 - np.exp(-t * 34)) / 34)) * np.exp(-t * 9.5) * np.minimum(1, t / 0.002)
    tok = np.tanh(tok * 1.5) / 1.5
    h = saniye(0.09)
    for v in range(int(SURE / VURUS) * 2):
        an = v * VURUS / 2
        calar = (giris - 0.05 <= an < sir) or (bitis - 0.05 <= an < SURE - OLCU)
        if not calar:
            continue
        if v % 2 == 0 and (v // 2) % 4 in (0, 2):
            ekle(davul, an, tok, guc=0.30)
        if v % 8 == 7:
            ekle(davul, an, tok, guc=0.13)
        g = suz(rng.standard_normal(len(h)), "highpass", 6500) * np.exp(-h * (60 if v % 2 else 110))
        ekle(firca, an + rng.normal(0, 0.003), g, pan=0.3 if v % 2 else -0.25, guc=0.020 if v % 2 else 0.011)
        if (v // 2) % 4 == 2 and v % 2 == 0:
            s = suz(rng.standard_normal(len(t)), "bandpass", [900, 5200]) * np.exp(-t * 19) * np.minimum(1, t / 0.004)
            ekle(firca, an, s, pan=0.1, guc=0.036)
    b = saniye(OLCU)
    for i, (m, _) in enumerate(AKORLAR):
        an = i * OLCU
        f = nota(m)
        y = (np.sin(2 * np.pi * f * b) + 0.3 * np.sin(4 * np.pi * f * b) + 0.1 * np.sin(6 * np.pi * f * b)) * np.minimum(1, b / 0.03) * np.minimum(1, (OLCU - b) / 0.12)
        ekle(bas, an, y * np.interp(b, [0, OLCU], [1, 0.75]), guc=0.085 if i else 0.05)
    # Bas, vuruş anında çekilir: dipte yer açılır.
    cek = np.clip(izle(davul[0], 1, 90) / 0.25, 0, 1)
    return davul, bas * (1 - 0.65 * cek), firca


# ---------------------------------------------------------------- Efektler
def tik():
    """Fare tıklaması: basış ve bırakış."""
    t = saniye(0.14)
    v = lambda f, an, g: np.where(t >= an, np.sin(2 * np.pi * f * (t - an)) * np.exp(-np.maximum(0, t - an) * 420) * g, 0)
    g = suz(rng.standard_normal(len(t)), "bandpass", [1800, 7000])
    return v(1500, 0, 0.5) + v(2300, 0.085, 0.3) + g * (np.exp(-t * 520) * 0.35 + np.where(t > 0.085, np.exp(-np.maximum(0, t - 0.085) * 620) * 0.2, 0))


def esinti(sure, tepe=0.62):
    """Geçiş: yükselip inen, soldan sağa akan hava."""
    t = saniye(sure)
    x = t / sure
    g = rng.standard_normal(len(t))
    bantlar = [(250, 700), (700, 1800), (1800, 4600)]
    merkez = np.where(x < tepe, x / tepe, (1 - x) / (1 - tepe))
    y = sum(suz(g, "bandpass", list(b)) * np.exp(-((merkez - k) / 0.42) ** 2) for b, k in zip(bantlar, (0.25, 0.6, 0.95)))
    y *= np.sin(np.pi * np.where(x < tepe, x / tepe / 2, 0.5 + (x - tepe) / (1 - tepe) / 2)) ** 2
    a = x * np.pi / 2
    return np.stack([y * np.cos(a), y * np.sin(a)])


def darbe():
    """Ad belirirken: derin, yumuşak vuruş."""
    t = saniye(2.6)
    alt = np.sin(2 * np.pi * (38 * t + 42 * (1 - np.exp(-t * 7)) / 7)) * np.exp(-t * 2.1)
    hava = suz(rng.standard_normal(len(t)), "lowpass", 420) * np.exp(-t * 5) * 0.6
    return (alt + hava) * np.minimum(1, t / 0.006)


def cam(m, sure=2.6):
    t, f = saniye(sure), nota(m)
    return sum(g * np.sin(2 * np.pi * f * k * t) * np.exp(-t * h) for k, g, h in [(1, 1, 2.2), (2.76, 0.28, 4.5), (5.4, 0.1, 8)]) * np.minimum(1, t / 0.003)


def baloncuk(f0, f1):
    t = saniye(0.16)
    return np.sin(2 * np.pi * (f0 * t + (f1 - f0) * t * t / 0.32)) * np.exp(-t * 26) * np.minimum(1, t / 0.004)


def efektler(sahne, an):
    kuru, islak = np.zeros((2, N)), np.zeros((2, N))
    for t in [sahne[1], sahne[2], sahne[5], sahne[6]]:
        ekle(islak, t - 0.55, esinti(1.15), guc=0.17)
    ekle(islak, sahne[1] + 0.12, darbe(), guc=0.24)
    ekle(islak, sahne[6] + 0.12, darbe(), guc=0.28)
    for k in ("mac", "pc", "rdp", "kopya"):
        ekle(kuru, an[k], tik(), pan=-0.1, guc=0.17)
    for k, g in (("mac", 0.12), ("pc", 0.075), ("rdp", 0.075)):
        ekle(islak, an[k] - 0.03, esinti(0.6, 0.3), guc=g)
    # Kopyalanan metin geçer, yapışır; dosya düşer.
    ekle(islak, an["kopya"] + 0.1, esinti(an["yapistir"] - an["kopya"] - 0.05, 0.75), guc=0.08)
    ekle(islak, an["yapistir"], baloncuk(520, 880), pan=0.3, guc=0.13)
    ekle(islak, an["birak"], baloncuk(700, 350), pan=-0.2, guc=0.16)
    # Rakamlar dönerken hafif tıkırtı, tutunca iki ekran aynı akoru çalar.
    for t in np.arange(sahne[5] + 0.5, an["kod"], 0.11):
        ekle(kuru, t, tik(), pan=rng.uniform(-0.6, 0.6), guc=0.035)
    for m, p in ((77, -0.5), (81, 0.5), (84, 0)):
        ekle(islak, an["kod"], cam(m), pan=p, guc=0.045)
    return kuru, islak


# ---------------------------------------------------------------- Karışım
def cumleler(dil, girdi, es=0.24):
    return [stuyo(sikla(oku(girdi / f"{dil}{i}.wav"), es)) for i in range(7)]


def kur(dil, sesler, cikti, sureler=None, ad=None):
    global rng
    rng = np.random.default_rng(11)  # müzik ve efektler her dilde aynı
    # İki dile ortak zamanda her cümlenin uzunu yer tutar: sondaki pay kısalır.
    yer, pay = zamanla(sureler, 1.4) if sureler else zamanla([len(s) / HZ for s in sesler])
    sahne = [0.0] + [round(t - 0.22, 4) for t in yer[1:]]
    son = sahne + [SURE]
    ara = lambda i, o: round((sahne[i] + (son[i + 1] - sahne[i]) * o) / (VURUS / 4)) * (VURUS / 4)
    an = {"mac": ara(2, 0.52), "kopya": ara(3, 0.40), "yapistir": ara(3, 0.58), "birak": ara(3, 0.93), "pc": ara(4, 0.20), "rdp": ara(4, 0.56), "kod": ara(5, 0.62)}

    soz = np.zeros((2, N))
    for t, s in zip(yer, sesler):
        ekle(soz, t, s)
    soz = soz + 0.055 * odaya(soz, yanki_odasi(0.5, 0.012, 3500))

    salon = yanki_odasi(2.8, 0.028, 2600)
    davul, bas, firca = ritim(sahne[2], sahne[5], sahne[6])
    yay, pno = yayli(), ezgi()
    muzik = yay + 0.25 * odaya(yay, salon) + pno + 0.55 * odaya(pno, salon) + davul + bas + firca + 0.12 * odaya(firca, salon)
    muzik = np.stack([suz(k, "highpass", 32) for k in muzik])
    kuru, islak = efektler(sahne, an)
    efekt = kuru + islak + 0.45 * odaya(islak, salon)

    # Söz varken müzik çekilir: bütünü biraz, konuşmanın bandı daha çok.
    kisma = np.clip(izle(soz[0], 25, 260) / 0.09, 0, 1)
    muzik *= db(-21 - lufs(muzik))
    orta = np.stack([sosfiltfilt(sos("bandpass", [450, 4200]), k) for k in muzik])
    muzik = (muzik - orta * 0.5 * kisma) * db(-6.5 * kisma)
    t = np.arange(N) / HZ
    # Son söz bitince müzik sahneyi devralır.
    bitti = yer[-1] + len(sesler[-1]) / HZ
    muzik *= db(4 * np.clip((t - bitti) / 0.5, 0, 1))
    solma = np.minimum(1, t / 0.35) * np.clip((SURE - t) / 1.5, 0, 1) ** 1.2
    hat = soz + (muzik * db(1.5) + efekt) * solma

    # Bütünü: hafif yapıştırıcı sıkıştırma, hedef yükseklik, tepe sınırı.
    birlik = np.abs(hat).max(0)
    hat *= db(-np.maximum(0, 20 * np.log10(np.maximum(izle(birlik, 15, 180), 1e-6)) + 11) * 0.35)
    hat *= db(-15 - lufs(hat))
    tavan = db(-1.5)
    for _ in range(2):
        fazla = np.maximum(1, izle(np.abs(hat).max(0), 0.2, 60) / tavan)
        hat /= np.minimum.reduce([fazla, np.full(N, 4.0)])
    hat = np.clip(hat, -tavan, tavan)

    with wave.open(str(cikti / f"{ad or dil}.wav"), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(HZ)
        w.writeframes((hat.T * 32767 + rng.uniform(-0.5, 0.5, hat.T.shape)).astype("<i2").tobytes())
    metin = json.loads((pathlib.Path(__file__).parent / "metin.json").read_text(encoding="utf-8"))[dil]
    bilgi = {"dil": dil, "sure": SURE, "sahne": sahne, "soz": [[t, round(t + len(s) / HZ, 3), m] for t, s, m in zip(yer, sesler, metin)], "an": an}
    (cikti / f"{ad or dil}.json").write_text(json.dumps(bilgi, ensure_ascii=False), encoding="utf-8")
    fark = lufs(soz) - lufs(muzik * db(1.5) * np.where(kisma > 0.5, 1, 0))
    print(f"{dil}: boşluk {pay} sn, {lufs(hat):.1f} LUFS, tepe {20 * np.log10(np.abs(hat).max()):.1f} dB, söz müzikten {fark:.1f} dB yukarıda, sahneler {sahne}")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("girdi", type=pathlib.Path)
    p.add_argument("cikti", type=pathlib.Path)
    p.add_argument("--dil", default="tr,en")
    p.add_argument("--cift", action="store_true")
    a = p.parse_args()
    a.cikti.mkdir(parents=True, exist_ok=True)
    hepsi = {dil: cumleler(dil, a.girdi, 0.19 if a.cift else 0.24) for dil in (("tr", "en") if a.cift else a.dil.split(","))}
    ortak = [max(len(s[i]) for s in hepsi.values()) / HZ for i in range(7)] if a.cift else None
    for dil, sesler in hepsi.items():
        kur(dil, sesler, a.cikti, ortak, f"cift-{dil}" if a.cift else None)
