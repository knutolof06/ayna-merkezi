"""Ayna logosu: assets/icon.ico (16–256 px), exe'ye gömülecek assets/icon.res ve assets/logo.png.

Logo: yuvarlak köşeli mavi→mor zemin üstünde iki ekran. Önde bu bilgisayarın ekranı (ayaklı), arkada yarı
saydam ikinci ekran: aynı masaüstü başka bir bilgisayarda ("ayna"). Öndeki ekranın camında aynayı anlatan
iki çapraz parıltı. Pillow ile 1024 px'te çizilip küçültülür; 16 px'te de iki ekran seçilsin diye çizgiler kalın.

Kullanım: python -I tools/make_icon.py
"""
import io
import os
import struct

from PIL import Image, ImageChops, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets")
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
N = 1024


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def layer():
    return Image.new("RGBA", (N, N), (0, 0, 0, 0))


def draw_logo():
    img = layer()
    # Zemin: çapraz gradyan, yuvarlak köşeli kare; üst kenarda hafif ışık.
    grad = Image.new("RGBA", (N, N))
    top, bottom = (22, 131, 255, 255), (106, 76, 240, 255)
    gp = grad.load()
    for y in range(N):
        for x in range(N):
            gp[x, y] = lerp(top, bottom, (x + y) / (2 * N))
    mask = Image.new("L", (N, N), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, N - 1, N - 1], radius=230, fill=255)
    img.paste(grad, (0, 0), mask)
    shine = Image.new("L", (N, N), 0)
    ImageDraw.Draw(shine).ellipse([-300, -760, N + 300, 360], fill=34)
    img.alpha_composite(Image.merge("RGBA", (*[Image.new("L", (N, N), 255)] * 3, ImageChops.multiply(shine, mask))))

    white = (255, 255, 255, 255)
    front = [150, 330, 720, 700]
    # Arkadaki ekran: yarı saydam; öndeki ekranın çevresinden oyulur (üst üste binmesin, arası boş kalsın).
    back = layer()
    ImageDraw.Draw(back).rounded_rectangle([330, 190, 880, 545], radius=46, outline=white, width=44)
    hole = Image.new("L", (N, N), 255)
    ImageDraw.Draw(hole).rounded_rectangle([front[0] - 40, front[1] - 40, front[2] + 40, front[3] + 40], radius=88, fill=0)
    alpha = ImageChops.multiply(back.getchannel("A"), hole).point(lambda v: v * 150 // 255)
    back.putalpha(alpha)
    img.alpha_composite(back)

    d = ImageDraw.Draw(img)
    # Öndeki ekran ve ayağı.
    d.rounded_rectangle(front, radius=48, outline=white, width=48)
    d.rectangle([385, 700, 485, 790], fill=white)
    d.rounded_rectangle([280, 778, 590, 828], radius=25, fill=white)
    # Camdaki parıltı: iki çapraz çizgi, ekranın içine kırpılır.
    glint = layer()
    g = ImageDraw.Draw(glint)
    for (x0, y0, x1, y1), w, a in (((300, 618, 500, 418), 40, 210), ((430, 618, 570, 478), 26, 120)):
        # Yuvarlak uçlu çizgi (Pillow'un çizgisi düz biter).
        g.line([(x0, y0), (x1, y1)], fill=(255, 255, 255, a), width=w)
        for x, y in ((x0, y0), (x1, y1)):
            g.ellipse([x - w / 2, y - w / 2, x + w / 2, y + w / 2], fill=(255, 255, 255, a))
    inside = Image.new("L", (N, N), 0)
    ImageDraw.Draw(inside).rounded_rectangle([front[0] + 60, front[1] + 60, front[2] - 60, front[3] - 60], radius=20, fill=255)
    glint.putalpha(ImageChops.multiply(glint.getchannel("A"), inside))
    img.alpha_composite(glint)
    return img


def ico_and_res(img):
    images = []
    for s in SIZES:
        im = img.resize((s, s), Image.LANCZOS)
        buf = io.BytesIO()
        im.save(buf, format="PNG")
        images.append((s, buf.getvalue()))

    # .ico
    ico = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    data = b""
    for s, png in images:
        b = 0 if s >= 256 else s
        ico += struct.pack("<BBBBHHII", b, b, 0, 0, 1, 32, len(png), offset + len(data))
        data += png
    ico += data

    # .res (Win32 kaynak dosyası): RT_ICON (3) her boyut için, RT_GROUP_ICON (14) ad 1.
    def entry(rtype, name, payload, flags):
        header = struct.pack("<II", len(payload), 32)
        header += struct.pack("<HH", 0xFFFF, rtype) + struct.pack("<HH", 0xFFFF, name)
        header += struct.pack("<IHHII", 0, flags, 0x0409, 0, 0)
        pad = (-len(payload)) % 4
        return header + payload + b"\0" * pad

    res = struct.pack("<II", 0, 32) + struct.pack("<HHHH", 0xFFFF, 0, 0xFFFF, 0) + struct.pack("<IHHII", 0, 0, 0, 0, 0)
    group = struct.pack("<HHH", 0, 1, len(images))
    for i, (s, png) in enumerate(images, start=1):
        res += entry(3, i, png, 0x1010)
        b = 0 if s >= 256 else s
        group += struct.pack("<BBBBHHIH", b, b, 0, 0, 1, 32, len(png), i)
    res += entry(14, 1, group, 0x1030)
    return ico, res


def main():
    os.makedirs(OUT, exist_ok=True)
    img = draw_logo()
    ico, res = ico_and_res(img)
    img.resize((512, 512), Image.LANCZOS).save(os.path.join(OUT, "logo.png"))
    with open(os.path.join(OUT, "icon.ico"), "wb") as f:
        f.write(ico)
    with open(os.path.join(OUT, "icon.res"), "wb") as f:
        f.write(res)
    print("ok", len(ico), len(res))


if __name__ == "__main__":
    main()
