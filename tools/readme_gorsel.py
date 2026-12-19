"""README görselleri: canlı başlık (hero.svg), ayna çizgisi (cizgi.svg) ve simgeler. Hepsi kendi başına oynayan SVG.

    python tools/readme_gorsel.py
"""
import pathlib

KOK = pathlib.Path(__file__).resolve().parent.parent / "assets" / "readme"
HARF = "M20 236 114 20l94 216M272 4l92 116L456 4M364 112v124M548 236V30l160 180V4M772 236 866 20l94 216"
OK = "M2 2v25l6-6 4.4 10.4 4.6-2L12.6 19H21z"
W, H, ORTA = 1280, 560, 292
SURE = "13s"
X = [150, 420, 700, 1120, 860, 520, 150]
Y = [210, 120, 225, 130, 60, 200, 210]
ZAMAN = "0;.17;.34;.52;.68;.84;1"
YAY = ";".join([".45 0 .55 1"] * 6)
IZ = [(96, 96, "Ctrl + C", "⌘ C"), (232, 60, "Explorer", "Finder"), (424, 48, "Ctrl + Z", "⌘ Z"), (652, 62, "Taskbar", "Dock"),
      (880, 44, "Delete", "⌘ ⌫"), (1078, 74, "Ctrl + V", "⌘ V"), (1120, 190, "C:\\Users", "~/"), (112, 206, "Alt", "⌥")]
YAZI = 'font-family="ui-monospace, Consolas, Menlo, monospace" font-size="17"'


def canli(ad, degerler):
    return f'<animate attributeName="{ad}" dur="{SURE}" repeatCount="indefinite" calcMode="spline" keyTimes="{ZAMAN}" keySplines="{YAY}" values="{";".join(map(str, degerler))}"/>'


def hero():
    en, kx = 820, (W - 820) / 2
    ky = ORTA - 16 - en * 240 / 980
    ust = "".join(f'<text x="{x}" y="{y}">{w}</text>' for x, y, w, _ in IZ)
    alt = "".join(f'<text transform="translate({x} {y}) scale(1 -1)">{m}</text>' for x, y, _, m in IZ)
    noktalar = ";".join(f"{x} {y}" for x, y in zip(X, Y))
    gez = f'<animateTransform attributeName="transform" type="translate" dur="{SURE}" repeatCount="indefinite" calcMode="spline" keyTimes="{ZAMAN}" keySplines="{YAY}" values="{noktalar}"/>'
    harf = f'd="{HARF}" transform="translate({kx} {ky:.1f}) scale({en / 980:.4f})" class="harf"'
    # Maske harflerin kendi ölçeğinde olmasın diye dış gruba uygulanır.
    yari = f'''<g id="yari">
        <circle r="430" fill="url(#hale)">{canli("cx", X)}{canli("cy", Y)}</circle>
        <path {harf} stroke="#1c2628"/>
        <g mask="url(#fener)"><path {harf} stroke="url(#gumus)"/></g>
      </g>'''
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="Ayna: the Windows pointer moves with a light above the mirror line, its reflection below is the Mac pointer">
  <defs>
    <radialGradient id="hale"><stop offset="0" stop-color="#ffe8ba" stop-opacity=".2"/><stop offset=".45" stop-color="#ffe8ba" stop-opacity=".06"/><stop offset="1" stop-color="#ffe8ba" stop-opacity="0"/></radialGradient>
    <radialGradient id="isik"><stop offset=".1" stop-color="#fff"/><stop offset=".5" stop-color="#777"/><stop offset="1" stop-color="#000"/></radialGradient>
    <linearGradient id="gumus" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#f7fbfb"/><stop offset=".35" stop-color="#9fb0b2"/><stop offset=".55" stop-color="#fff"/><stop offset="1" stop-color="#8fa1a4"/></linearGradient>
    <linearGradient id="sonum" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="1"/><stop offset="1" stop-color="#fff" stop-opacity=".3"/></linearGradient>
    <linearGradient id="cizgi"><stop offset="0" stop-color="#d5dedf" stop-opacity="0"/><stop offset=".5" stop-color="#d5dedf" stop-opacity=".35"/><stop offset="1" stop-color="#d5dedf" stop-opacity="0"/></linearGradient>
    <radialGradient id="parilti"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>
    <mask id="fener" maskUnits="userSpaceOnUse" x="0" y="0" width="{W}" height="{H}"><circle r="340" fill="url(#isik)">{canli("cx", X)}{canli("cy", Y)}</circle></mask>
    <mask id="dip" maskUnits="userSpaceOnUse" x="0" y="{ORTA}" width="{W}" height="{H - ORTA}"><rect y="{ORTA}" width="{W}" height="{H - ORTA}" fill="url(#sonum)"/></mask>
    <filter id="su" x="-3%" y="-10%" width="106%" height="120%"><feTurbulence type="fractalNoise" baseFrequency=".004 .04" numOctaves="1" seed="7"/><feDisplacementMap in="SourceGraphic" scale="9" xChannelSelector="R" yChannelSelector="G"><animate attributeName="scale" dur="5s" repeatCount="indefinite" values="6;15;6"/></feDisplacementMap><feGaussianBlur stdDeviation=".7"/></filter>
    <clipPath id="kose"><rect width="{W}" height="{H}" rx="22"/></clipPath>
    <clipPath id="ustkirp"><rect width="{W}" height="{ORTA}"/></clipPath>
    <style>.harf{{fill:none;stroke-width:24;stroke-miterlimit:8}}</style>
  </defs>
  <g clip-path="url(#kose)">
    <rect width="{W}" height="{H}" fill="#0a0e0f"/>
    <g clip-path="url(#ustkirp)">
      {yari}
      <g mask="url(#fener)" fill="#6aaeff" {YAZI}>{ust}</g>
    </g>
    <g mask="url(#dip)">
      <g transform="matrix(1 0 0 -1 0 {2 * ORTA})">
        <use href="#yari" filter="url(#su)"/>
        <g mask="url(#fener)" fill="#ffb169" {YAZI}>{alt}</g>
      </g>
    </g>
    <rect y="{ORTA - 1}" width="{W}" height="1.5" fill="url(#cizgi)"/>
    <ellipse cy="{ORTA}" rx="260" ry="2" fill="url(#parilti)">{canli("cx", X)}</ellipse>
    <g>{gez}<path d="{OK}" transform="scale(1.25)" fill="#fff" stroke="#111" stroke-width="1.6"/></g>
    <g transform="matrix(1 0 0 -1 0 {2 * ORTA})" opacity=".9"><g>{gez}<path d="{OK}" transform="scale(1.25 -1.25)" fill="#111" stroke="#fff" stroke-width="1.8"/></g></g>
  </g>
</svg>
'''


def cizgi():
    return '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 24" width="1280" height="24" role="presentation">
  <defs>
    <linearGradient id="c"><stop offset="0" stop-color="#8fa1a4" stop-opacity="0"/><stop offset=".5" stop-color="#8fa1a4" stop-opacity=".6"/><stop offset="1" stop-color="#8fa1a4" stop-opacity="0"/></linearGradient>
    <radialGradient id="w"><stop offset="0" stop-color="#6aaeff"/><stop offset="1" stop-color="#6aaeff" stop-opacity="0"/></radialGradient>
    <radialGradient id="m"><stop offset="0" stop-color="#ffa14f"/><stop offset="1" stop-color="#ffa14f" stop-opacity="0"/></radialGradient>
  </defs>
  <rect y="11.5" width="1280" height="1" fill="url(#c)"/>
  <ellipse cy="10.500" rx="150" ry="2.600" fill="url(#w)"><animate attributeName="cx" dur="9s" repeatCount="indefinite" calcMode="spline" keyTimes="0;.5;1" keySplines=".45 0 .55 1;.45 0 .55 1" values="220;1060;220"/></ellipse>
  <ellipse cy="13.500" rx="150" ry="2.600" fill="url(#m)"><animate attributeName="cx" dur="9s" repeatCount="indefinite" calcMode="spline" keyTimes="0;.5;1" keySplines=".45 0 .55 1;.45 0 .55 1" values="1060;220;1060"/></ellipse>
</svg>
'''


SIMGELER = {
    "mac": '<rect x="13" y="13" width="30" height="20" rx="3" stroke="#ffb169"/><path d="M28 33v6M21 41h14" stroke="#ffb169"/>',
    "uzak": '<path d="m15 18 10 10-10 10" stroke="#6aaeff"/><path d="m41 18-10 10 10 10" stroke="#ffb169"/>',
    "cubuk": '<path d="M11 40h34" stroke="#6aaeff"/><rect x="17" y="14" width="22" height="16" rx="3" stroke="#ffb169"/><circle cx="28" cy="40" r="3.500" fill="#ffe8ba" stroke="none"/>',
    "dil": '<circle cx="28" cy="28" r="16" stroke="#6aaeff"/><path d="M12 28h32M28 12c10 10 10 22 0 32-10-10-10-22 0-32" stroke="#ffb169"/>',
    "sir": '<rect x="15" y="25" width="26" height="18" rx="4" stroke="#6aaeff"/><path d="M20 25v-4a8 8 0 0 1 16 0v4" stroke="#ffb169"/><path d="M28 32v4" stroke="#ffe8ba"/>',
    "yeni": '<path d="M42 24a15 15 0 0 0-27-3" stroke="#6aaeff"/><path d="M14 12v9h9" stroke="#6aaeff"/><path d="M14 32a15 15 0 0 0 27 3" stroke="#ffb169"/><path d="M42 44v-9h-9" stroke="#ffb169"/>',
}


def simge(ic):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 56 56" width="56" height="56"><rect width="56" height="56" rx="14" fill="#0f1517"/><g fill="none" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">{ic}</g></svg>\n'


if __name__ == "__main__":
    yaz = lambda ad, m: (KOK / ad).write_text(m, encoding="utf-8", newline="\n")
    yaz("hero.svg", hero())
    yaz("cizgi.svg", cizgi())
    (KOK / "simge").mkdir(exist_ok=True)
    for ad, ic in SIMGELER.items():
        yaz(f"simge/{ad}.svg", simge(ic))
