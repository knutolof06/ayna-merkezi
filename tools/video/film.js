// 30 saniyelik tanıtım filmi. Her kare yalnız zamandan hesaplanır: ciz(t). Sahneler seslendirmenin zamanlarına bağlıdır
// (ses_karis.py'nin yazdığı bilgi). Görsel dil siteyle aynı: karanlık oda, ayna çizgisi, fener.
"use strict";

const W = 1920, H = 1080, ORTA = 540;
const R = { is: "#0a0e0f", gumus: "#d5dedf", soluk: "#93a3a6", lamba: "#ffe8ba", win: "#6aaeff", mac: "#ffb169" };
const tuval = document.getElementById("tuval");
const c = tuval.getContext("2d", { alpha: false });
let B = null; // bilgi: sahne, soz, an

// ------------------------------------------------------------------ Küçük araçlar
const sinir = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const oran = (t, a, b) => sinir((t - a) / (b - a));
const yum = (x) => x * x * (3 - 2 * x);
const cik = (x) => 1 - Math.pow(1 - x, 4);
const kar = (a, b, x) => a + (b - a) * x;
/** Hafif taşarak oturan yay. */
const yay = (x) => (x <= 0 ? 0 : x >= 1 ? 1 : 1 - Math.exp(-7 * x) * Math.cos(9 * x) * (1 - x));
// Çift sesli sürümde ekrandaki yazılar dilden bağımsızdır (verilmişse `cift`, yoksa kısa İngilizce).
const soz = (tr, en, cift = en) => (B.dil === "cift" ? cift : B.dil === "tr" ? tr : en);

function yazi(m, x, y, boy, { renk = R.gumus, kalin = 640, hiza = "left", aile = "Bricolage Grotesque", aralik = -0.035, alfa = 1 } = {}) {
  c.save();
  c.globalAlpha *= alfa;
  c.font = `${kalin} ${boy}px "${aile}", "Segoe UI Symbol"`;
  c.letterSpacing = `${boy * aralik}px`;
  c.textAlign = hiza;
  c.textBaseline = "alphabetic";
  c.fillStyle = renk;
  c.fillText(m, x, y);
  c.restore();
}

function kutu(x, y, w, h, r, dolgu, cizgi, kalin = 2) {
  c.beginPath();
  c.roundRect(x, y, w, h, r);
  if (dolgu) { c.fillStyle = dolgu; c.fill(); }
  if (cizgi) { c.strokeStyle = cizgi; c.lineWidth = kalin; c.stroke(); }
}

function isik(x, y, r, guc, renk = "255,232,186") {
  const g = c.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, `rgba(${renk},${guc})`);
  g.addColorStop(0.45, `rgba(${renk},${guc * 0.3})`);
  g.addColorStop(1, `rgba(${renk},0)`);
  c.fillStyle = g;
  c.fillRect(x - r, y - r, 2 * r, 2 * r);
}

const HARFLER = new Path2D("M20 236 114 20l94 216M272 4l92 116L456 4M364 112v124M548 236V30l160 180V4M772 236 866 20l94 216");
function harfler(x, y, w, boya, kalin = 24) {
  c.save();
  c.translate(x, y);
  c.scale(w / 980, w / 980);
  c.lineWidth = kalin;
  c.lineJoin = "miter";
  c.miterLimit = 8;
  c.strokeStyle = boya;
  c.stroke(HARFLER);
  c.restore();
}

const OK = new Path2D("M2 2v25l6-6 4.4 10.4 4.6-2L12.6 19H21z");
function imlec(x, y, mac, b = 2) {
  c.save();
  c.translate(x, y);
  c.scale(b, b);
  c.shadowColor = "rgba(0,0,0,.5)";
  c.shadowBlur = 8;
  c.shadowOffsetY = 3;
  c.fillStyle = mac ? "#111" : "#fff";
  c.fill(OK);
  c.shadowColor = "transparent";
  c.strokeStyle = mac ? "#fff" : "#111";
  c.lineWidth = 1.7;
  c.stroke(OK);
  c.restore();
}

// Üst yarının yansıması: ince dilimler hâlinde, su gibi kayarak.
const ust = new OffscreenCanvas(W, ORTA);
const u = ust.getContext("2d");
function yansit(t, guc, alfa = 0.6) {
  u.drawImage(tuval, 0, 0, W, ORTA, 0, 0, W, ORTA);
  c.fillStyle = R.is;
  c.fillRect(0, ORTA, W, ORTA);
  c.save();
  c.globalAlpha = alfa;
  for (let i = 0; i < ORTA; i += 2) {
    const kay = Math.sin(i * 0.045 + t * 2.3) * guc * (0.3 + i / ORTA) + Math.sin(i * 0.13 - t * 3.1) * guc * 0.35;
    c.drawImage(ust, 0, ORTA - i - 2, W, 2, kay, ORTA + i, W, 2);
  }
  c.restore();
  const g = c.createLinearGradient(0, ORTA, 0, H);
  g.addColorStop(0.1, "rgba(10,14,15,0)");
  g.addColorStop(0.95, R.is);
  c.fillStyle = g;
  c.fillRect(0, ORTA, W, ORTA);
}

function cizgi(x, alfa = 1) {
  c.save();
  c.globalAlpha *= alfa;
  let g = c.createLinearGradient(0, 0, W, 0);
  g.addColorStop(0, "rgba(213,222,223,0)");
  g.addColorStop(0.2, "rgba(213,222,223,.3)");
  g.addColorStop(0.8, "rgba(213,222,223,.3)");
  g.addColorStop(1, "rgba(213,222,223,0)");
  c.fillStyle = g;
  c.fillRect(0, ORTA - 1, W, 2);
  g = c.createRadialGradient(x, 0, 0, x, 0, 420);
  g.addColorStop(0, "rgba(255,255,255,.95)");
  g.addColorStop(1, "rgba(255,255,255,0)");
  c.fillStyle = g;
  c.fillRect(x - 420, ORTA - 2, 840, 4);
  c.restore();
}

/** Sahne geçişi: yeni sahne ayna çizgisinden iki yana açılır. */
function acil(p, cizim) {
  if (p <= 0) return;
  c.save();
  if (p < 1) {
    const y = cik(p) * (ORTA + 4);
    c.beginPath();
    c.rect(0, ORTA - y, W, 2 * y);
    c.clip();
  }
  cizim();
  c.restore();
  if (p < 1) {
    const y = cik(p) * (ORTA + 4);
    c.fillStyle = `rgba(255,255,255,${0.9 * (1 - p)})`;
    c.fillRect(0, ORTA - y - 2, W, 3);
    c.fillRect(0, ORTA + y - 1, W, 3);
  }
}

// ------------------------------------------------------------------ 1 · Oda: masada Windows, yansımada Mac
function oda(t) {
  const [a, b] = [B.sahne[0], B.sahne[1]];
  const s = oran(t, a, b);
  c.fillStyle = R.is;
  c.fillRect(0, 0, W, H);
  const x = kar(420, 1010, yum(oran(t, 0, b * 0.75)));
  const yan = cik(oran(t, 0.15, 1.1));
  isik(x, 330, 760, 0.2 * yan);
  // Çizgide duran ekran.
  const ex = 960, w = 620, h = 350, ey = ORTA - h - 74;
  const parla = yan * sinir(1.15 - Math.abs(x - ex) / 620, 0.1, 1);
  const g = c.createLinearGradient(ex - w / 2, ey, ex + w / 2, ey + h);
  g.addColorStop(0, "#173d6e");
  g.addColorStop(1, "#0d2340");
  c.save();
  c.globalAlpha = parla;
  kutu(ex - w / 2, ey, w, h, 18, g, R.gumus, 5);
  kutu(ex - 34, ey + h, 68, 54, 0, "#7d8b8e");
  kutu(ex - 130, ORTA - 20, 260, 18, 9, R.gumus);
  for (const [dx, dy] of [[0, 0], [1, 0], [0, 1], [1, 1]]) kutu(ex - 62 + dx * 64, ey + 110 + dy * 64, 58, 58, 5, R.win);
  c.restore();
  yansit(t, 2.5 + 6 * (1 - yan), 0.45 * yan);
  // Aynadaki ekran Mac'tir: ikinci cümlede ısınır.
  const m = yum(oran(t, a + (b - a) * 0.5, a + (b - a) * 0.78));
  if (m > 0) {
    const my = ORTA + 74;
    c.save();
    c.globalAlpha = m;
    const q = c.createLinearGradient(ex - 310, my, ex + 310, my + h);
    q.addColorStop(0, "#7c3b5e");
    q.addColorStop(0.55, "#e8735a");
    q.addColorStop(1, R.mac);
    kutu(ex - w / 2, my, w, h, 18, q, "#fff3df", 5);
    c.beginPath();
    c.arc(ex + 110, my + 190, 46, 0, 7);
    c.fillStyle = "#ffe7b5";
    c.fill();
    kutu(ex - 150, my + h - 44, 300, 30, 10, "rgba(255,255,255,.4)");
    c.restore();
    isik(ex, my + 170, 620, 0.16 * m, "255,177,105");
    yazi("Mac", 1330, 820, 116, { renk: R.mac, alfa: m });
  }
  yazi("Windows", 590 - 20 * (1 - yan), 340, 116, { renk: R.win, hiza: "right", alfa: yan });
  cizgi(x, yan);
  if (s > 0.02) imlec(x, 400, false, 2.2);
}

// ------------------------------------------------------------------ 2 ve 7 · Ad
function ad(t, a, son) {
  c.fillStyle = R.is;
  c.fillRect(0, 0, W, H);
  const p = oran(t, a, a + (son ? 1.6 : 1.8));
  const x = kar(260, 1660, yum(p));
  const w = son ? 1000 : 1240, ax = (W - w) / 2, ay = ORTA - 24 - (w * 240) / 980;
  isik(x, 380, 820, 0.17);
  harfler(ax, ay, w, "#1a2224");
  // Işığın geçtiği harfler gümüş kalır.
  const g = c.createLinearGradient(0, 0, 980, 0);
  const uc = sinir((x - ax) / w + 0.04, 0.001, 0.94);
  g.addColorStop(0, "#f7fbfb");
  g.addColorStop(uc * 0.5, "#9fb0b2");
  g.addColorStop(uc, "#ffffff");
  g.addColorStop(Math.min(1, uc + 0.06), "rgba(255,255,255,0)");
  harfler(ax, ay, w, g);
  yansit(t, 2.5 + 9 * (1 - p), 0.55);
  cizgi(x);
  if (son) {
    const q = cik(oran(t, a + 0.9, a + 1.7));
    yazi("github.com/knutolof06/ayna-merkezi", W / 2, 872 + 24 * (1 - q), 50, { hiza: "center", renk: R.lamba, kalin: 560, aralik: -0.01, alfa: q });
    yazi(soz("Windows 10, 11 ve macOS 13+ · ücretsiz", "Windows 10, 11 and macOS 13+ · free", "Windows 10, 11 · macOS 13+"), W / 2, 930 + 24 * (1 - q), 32, { hiza: "center", renk: R.soluk, kalin: 440, aralik: 0, alfa: q });
  }
}

// ------------------------------------------------------------------ 3, 4, 5 · Masaüstü
const GOREV = 88;
const SIMGE = { mac: 790, pc: 866, rdp: 942 };

function duvar() {
  const g = c.createRadialGradient(340, 0, 0, 340, 0, 1750);
  g.addColorStop(0, "#1f5da8");
  g.addColorStop(0.75, "#0d2340");
  g.addColorStop(1, "#0a1a30");
  c.fillStyle = g;
  c.fillRect(0, 0, W, H);
  c.fillStyle = "rgba(106,174,255,.12)";
  for (const [x, w] of [[1060, 210], [1350, 80]]) {
    c.beginPath();
    c.moveTo(x + 560, 0);
    c.lineTo(x + 560 + w, 0);
    c.lineTo(x + w, H);
    c.lineTo(x, H);
    c.fill();
  }
}

function simge(tur, x, y, b, yanik) {
  const renk = { mac: "#c8703a", pc: "#2a6fd0", rdp: "#23805a" }[tur];
  kutu(x - b / 2, y - b / 2, b, b, b * 0.24, renk);
  c.save();
  c.translate(x - b * 0.32, y - b * 0.32);
  c.scale((b * 0.64) / 24, (b * 0.64) / 24);
  c.strokeStyle = c.fillStyle = "#fff";
  c.lineWidth = 2;
  c.lineCap = c.lineJoin = "round";
  if (tur === "mac") { c.beginPath(); c.roundRect(3, 4, 18, 12, 2); c.moveTo(9, 20); c.lineTo(15, 20); c.moveTo(12, 16); c.lineTo(12, 20); c.stroke(); }
  if (tur === "pc") for (const [i, j] of [[4, 4], [13, 4], [4, 13], [13, 13]]) c.fillRect(i, j, 7, 7);
  if (tur === "rdp") { c.beginPath(); c.moveTo(5, 8); c.lineTo(10, 12); c.lineTo(5, 16); c.moveTo(19, 8); c.lineTo(14, 12); c.lineTo(19, 16); c.stroke(); }
  c.restore();
  if (yanik > 0) kutu(x - 13 * yanik, y + b / 2 + 5, 26 * yanik, 5, 2.5, R.lamba);
}

function gorevCubugu(t) {
  c.fillStyle = "rgba(10,20,32,.9)";
  c.fillRect(0, H - GOREV, W, GOREV);
  const y = H - GOREV / 2 - 3;
  for (const tur of ["mac", "pc", "rdp"]) simge(tur, SIMGE[tur], y, 58, cik(oran(t, B.an[tur], B.an[tur] + 0.3)));
  c.fillStyle = "rgba(255,255,255,.22)";
  c.fillRect(992, y - 20, 2, 40);
  for (const [dx, dy] of [[0, 0], [1, 0], [0, 1], [1, 1]]) kutu(1024 + dx * 20, y - 19 + dy * 20, 18, 18, 2, R.win);
  for (let i = 0; i < 4; i++) kutu(1094 + i * 62, y - 22, 44, 44, 10, "rgba(255,255,255,.13)");
}

const LISTE = () => [soz("tatil.jpg", "holiday.jpg"), soz("sunum.key", "slides.key"), soz("notlar.txt", "notes.txt")];

/** Pencerenin içi (1180×738). */
function icerik(tur, t) {
  const w = 1180, h = 738;
  if (tur === "mac") {
    const g = c.createRadialGradient(820, 270, 0, 820, 270, 900);
    g.addColorStop(0, "#ffc27e");
    g.addColorStop(0.5, "#e8735a");
    g.addColorStop(1, "#7c3b5e");
    c.fillStyle = g;
    c.fillRect(0, 0, w, h);
    c.fillStyle = "#ffe7b5";
    c.beginPath(); c.arc(830, 270, 44, 0, 7); c.fill();
    for (const [x, y, r, k] of [[120, 900, 330, "#6b2f45"], [1120, 930, 380, "#8d3f45"], [600, 1010, 380, "#3c1f3c"]]) { c.fillStyle = k; c.beginPath(); c.arc(x, y, r, 0, 7); c.fill(); }
    c.fillStyle = "rgba(255,255,255,.3)";
    c.fillRect(0, 0, w, 36);
    yazi("Finder", 22, 25, 19, { renk: "#20110f", kalin: 700, aralik: 0 });
    [soz("Dosya", "File"), soz("Düzen", "Edit"), soz("Görüntü", "View")].forEach((m, i) => yazi(m, 106 + i * 78, 25, 18, { renk: "#20110f", kalin: 450, aralik: 0 }));
    // Finder
    c.save();
    c.shadowColor = "rgba(40,10,20,.4)"; c.shadowBlur = 40; c.shadowOffsetY = 14;
    kutu(90, 96, 520, 390, 14, "#fbf8f4");
    c.restore();
    c.save();
    c.beginPath(); c.roundRect(90, 96, 520, 390, 14); c.clip();
    c.fillStyle = "#ece6de"; c.fillRect(90, 96, 520, 54);
    ["#f2604f", "#f5bd3f", "#56c04a"].forEach((k, i) => { c.fillStyle = k; c.beginPath(); c.arc(116 + i * 24, 123, 8, 0, 7); c.fill(); });
    yazi(soz("İndirilenler", "Downloads"), 200, 131, 23, { renk: "#2a2320", kalin: 620, aralik: -0.01 });
    const yeni = cik(oran(t, B.an.birak, B.an.birak + 0.35));
    const satir = [...(yeni > 0 ? [soz("rapor.pdf", "report.pdf")] : []), ...LISTE()];
    satir.forEach((m, i) => {
      const y = 158 + (i - (yeni > 0 ? 1 - yeni : 0)) * 50;
      const ilk = yeni > 0 && i === 0;
      c.fillStyle = ilk ? R.mac : i % 2 ? "#fbf8f4" : "#f3eee7";
      c.globalAlpha = ilk ? yeni : 1;
      c.fillRect(90, y, 520, 50);
      yazi(m, 118, y + 33, 24, { renk: "#2a2320", kalin: 450, aralik: -0.01 });
      c.globalAlpha = 1;
    });
    c.restore();
    // Not: yapıştırılan metin
    const n = cik(oran(t, B.an.kopya - 0.5, B.an.kopya));
    if (n > 0) {
      c.save();
      c.globalAlpha = n;
      c.shadowColor = "rgba(40,10,20,.4)"; c.shadowBlur = 40; c.shadowOffsetY = 14;
      kutu(700, 360, 400, 210, 14, "#fff6cf");
      c.shadowColor = "transparent";
      yazi(soz("Not", "Note", "Ayna"), 728, 404, 24, { renk: "#7a6a35", kalin: 600, aralik: 0 });
      const y = cik(oran(t, B.an.yapistir, B.an.yapistir + 0.3));
      if (y > 0) {
        kutu(722, 430, 356 * y, 52, 6, `rgba(255,177,105,${0.75 * (1 - oran(t, B.an.yapistir + 0.4, B.an.yapistir + 1.3))})`);
        yazi(soz("Toplantı saat 15.00'te", "Meeting at 3 pm", "15:00  Ayna ✓"), 732, 466, 31, { renk: "#2a2320", kalin: 560, aralik: -0.02, alfa: y });
      }
      c.restore();
    }
    kutu(w / 2 - 205, h - 78, 410, 62, 18, "rgba(255,255,255,.3)");
    ["#fff", "#3f87ff", "#4bbf5b", "#f6c445", "#ef5b4c", "#4a4144"].forEach((k, i) => kutu(w / 2 - 190 + i * 65, h - 70, 46, 46, 12, k));
  } else if (tur === "pc") {
    const g = c.createLinearGradient(0, 0, w, h);
    g.addColorStop(0, "#1c6b6b"); g.addColorStop(1, "#0c2f3c");
    c.fillStyle = g; c.fillRect(0, 0, w, h);
    kutu(140, 120, 900, 480, 14, "#eef4f5");
    yazi("STUDIO-PC", 180, 184, 36, { renk: "#16272c" });
    for (let i = 0; i < 8; i++) kutu(180 + (i % 4) * 212, 224 + Math.floor(i / 4) * 176, 180, 136, 14, i % 3 === 2 ? "#8db8c1" : "#f0bd4b");
  } else {
    c.fillStyle = "#101418"; c.fillRect(0, 0, w, h);
    const s = [["SERVER-01", "", "#fff"], [soz("oturum", "session"), soz("yönetici", "admin")], [soz("durum", "status"), soz("çevrimiçi", "online")]];
    s.forEach(([m, n, k], i) => { yazi(m, 90, 130 + i * 82, 44, { aile: "Martian Mono", kalin: 400, aralik: -0.02, renk: k || "#7fb89a" }); yazi(n, 400, 130 + i * 82, 44, { aile: "Martian Mono", kalin: 400, aralik: -0.02, renk: "#b8f0cf" }); });
    c.strokeStyle = "#4ad08a"; c.lineWidth = 6; c.lineJoin = "round"; c.beginPath();
    for (let i = 0; i <= 60; i++) { const y = 560 - 70 * Math.abs(Math.sin(i * 0.5 + t * 2)) * (0.4 + 0.6 * Math.sin(i * 0.17) ** 2); i ? c.lineTo(90 + i * 16.6, y) : c.moveTo(90, y); }
    c.stroke();
  }
}

/** Pencere görev çubuğunun üstünde, alt ortasından büyür. `cx`: ortası. */
function pencere(tur, cx, olcek, t) {
  if (olcek <= 0.01) return;
  const w = 1180, h = 738, alt = H - GOREV - 20;
  c.save();
  c.translate(cx, alt);
  c.scale(olcek, olcek);
  c.translate(-w / 2, -h);
  c.save();
  c.shadowColor = "rgba(0,0,0,.6)"; c.shadowBlur = 70; c.shadowOffsetY = 28;
  kutu(0, 0, w, h, 18, "#111");
  c.restore();
  c.beginPath(); c.roundRect(0, 0, w, h, 18); c.clip();
  icerik(tur, t);
  c.restore();
}

function dosya(x, y, alfa = 1) {
  c.save();
  c.globalAlpha *= alfa;
  c.shadowColor = "rgba(0,0,0,.45)"; c.shadowBlur = 20; c.shadowOffsetY = 8;
  kutu(x - 38, y - 48, 76, 96, [8, 26, 8, 8], "#f6f4ee");
  c.shadowColor = "transparent";
  c.fillStyle = "#e5523f"; c.fillRect(x - 26, y + 8, 52, 22);
  c.restore();
  yazi(soz("rapor.pdf", "report.pdf"), x, y + 82, 25, { hiza: "center", renk: "#fff", kalin: 480, aralik: 0, alfa });
}

function tus(m, x, y, p, renk) {
  if (p <= 0) return;
  c.save();
  c.font = '600 46px "Bricolage Grotesque", "Segoe UI Symbol"';
  const w = c.measureText(m).width + 64;
  c.translate(x, y);
  c.scale(0.6 + 0.4 * yay(p), 0.6 + 0.4 * yay(p));
  c.globalAlpha = sinir(p * 3);
  c.shadowColor = "rgba(0,0,0,.5)"; c.shadowBlur = 30; c.shadowOffsetY = 12;
  kutu(-w / 2, -44, w, 88, 20, "#0e1416", renk, 3);
  c.restore();
  yazi(m, x, y + 16, 46, { hiza: "center", renk, kalin: 600, aralik: 0, alfa: sinir(p * 3) });
}

/** Anahtar noktalar arasında yumuşak yol: [zaman, x, y]. */
function yol(t, noktalar) {
  if (t <= noktalar[0][0]) return noktalar[0].slice(1);
  for (let i = 1; i < noktalar.length; i++) {
    const [b, x, y] = noktalar[i], [a, x0, y0] = noktalar[i - 1];
    if (t <= b) { const p = yum((t - a) / (b - a)); return [kar(x0, x, p), kar(y0, y, p)]; }
  }
  return noktalar[noktalar.length - 1].slice(1);
}

function masaustu(t) {
  const { sahne, an } = B;
  const cy = H - GOREV / 2;
  const tut = an.birak - 0.95;
  const yer = yol(t, [
    [sahne[2], 1380, 700], [an.mac - 0.25, SIMGE.mac + 8, cy + 4], [an.mac + 0.35, SIMGE.mac + 8, cy + 4],
    [sahne[3] + 0.5, 760, 640], [sahne[3] + 1.3, 1180, 480], [an.kopya - 0.45, 1000, 620], [an.kopya - 0.05, 300, 586],
    [an.kopya + 0.2, 300, 586], [an.yapistir - 0.1, 1190, 700], [an.yapistir + 0.35, 1190, 700], [tut - 0.1, 176, 170], [tut + 0.12, 176, 170],
    [an.birak - 0.05, 720, 470], [an.birak + 0.2, 720, 470], [an.pc - 0.15, SIMGE.pc + 8, cy + 4], [an.pc + 0.25, SIMGE.pc + 8, cy + 4],
    [an.rdp - 0.15, SIMGE.rdp + 8, cy + 4], [an.rdp + 0.4, SIMGE.rdp + 8, cy + 4], [sahne[5], 1180, 880],
  ]);
  // Kamera: önce görev çubuğuna yakın, pencere açılırken geri çekilir.
  const yakin = 1 + 1.15 * (1 - yum(oran(t, an.mac - 0.05, an.mac + 0.75)));
  c.save();
  const ox = kar(960, SIMGE.mac + 60, (yakin - 1) / 1.15);
  c.translate(960, H);
  c.scale(yakin, yakin);
  c.translate(-ox, -H);
  duvar();

  const suruk = t >= tut && t < an.birak;
  if (t < tut) dosya(150, 140);
  // Not defteri (Windows): kopyalanan metin.
  const n = cik(oran(t, sahne[3] + 0.9, sahne[3] + 1.4)) * (1 - oran(t, an.yapistir + 0.5, an.yapistir + 0.9));
  if (n > 0) {
    c.save();
    c.globalAlpha = n;
    c.translate(-40 * (1 - n), 0);
    c.shadowColor = "rgba(0,0,0,.5)"; c.shadowBlur = 40; c.shadowOffsetY = 16;
    kutu(36, 470, 318, 190, 12, "#f7fafb");
    c.shadowColor = "transparent";
    kutu(36, 470, 318, 44, [12, 12, 0, 0], "#dce8f4");
    kutu(54, 548, 282 * cik(oran(t, an.kopya - 0.4, an.kopya - 0.05)), 44, 4, "#a9d0ff");
    yazi(soz("Toplantı saat 15.00'te", "Meeting at 3 pm", "15:00  Ayna ✓"), 60, 579, 25.5, { renk: "#14202a", kalin: 480, aralik: -0.02 });
    c.restore();
  }

  // Pencereler: üç ekran görev çubuğunun üstünde yan yana dizilir.
  const p1 = yum(oran(t, an.pc, an.pc + 0.5)), p2 = yum(oran(t, an.rdp, an.rdp + 0.5));
  pencere("mac", kar(kar(960, 590, p1), 346, p2), yay(oran(t, an.mac, an.mac + 0.75)) * kar(kar(1, 0.68, p1), 0.5, p2), t);
  pencere("pc", kar(1390, 960, p2), yay(oran(t, an.pc + 0.05, an.pc + 0.75)) * kar(0.62, 0.5, p2), t);
  pencere("rdp", 1574, yay(oran(t, an.rdp + 0.05, an.rdp + 0.75)) * 0.5, t);
  gorevCubugu(t);

  // Kopyalanan metin camdan geçer.
  const uc = oran(t, an.kopya + 0.1, an.yapistir);
  if (uc > 0 && uc < 1) {
    const q = yum(uc), x = kar(195, 1290, q), y = kar(560, 690, q) - 190 * Math.sin(Math.PI * q);
    isik(x, y, 190, 0.6);
    kutu(x - 90, y - 9, 180, 18, 9, R.lamba);
  }
  tus("Ctrl + C", 195, 730, oran(t, an.kopya - 0.05, an.kopya + 0.3) * (1 - oran(t, an.yapistir + 0.3, an.yapistir + 0.5)), R.win);
  tus("⌘ V", 1290, 846, oran(t, an.yapistir - 0.1, an.yapistir + 0.25) * (1 - oran(t, an.yapistir + 1.0, an.yapistir + 1.2)), R.mac);
  if (suruk) dosya(yer[0] - 10, yer[1] - 8, 0.92);

  // Tıklama halkası ve imleç: Mac penceresine girince Mac imleci olur.
  for (const a of [an.mac, an.kopya, an.pc, an.rdp]) {
    const p = oran(t, a, a + 0.5);
    if (p > 0 && p < 1) { c.strokeStyle = `rgba(255,232,186,${1 - p})`; c.lineWidth = 4; c.beginPath(); c.arc(yer[0], yer[1], 12 + 62 * cik(p), 0, 7); c.stroke(); }
  }
  const icinde = t > an.mac + 0.4 && t < an.pc && yer[0] > 370 && yer[0] < 1550 && yer[1] > 234 && yer[1] < 972;
  imlec(yer[0], yer[1], icinde, yakin > 1.5 ? 1.5 : 1.8);
  c.restore();
}

// ------------------------------------------------------------------ 6 · Sır
function sir(t) {
  const a = B.sahne[5], b = B.sahne[6];
  const g = c.createLinearGradient(0, 0, 260, H);
  g.addColorStop(0, "#e9eeee"); g.addColorStop(0.45, "#b9c5c7"); g.addColorStop(0.6, "#dfe6e6"); g.addColorStop(1, "#a9b7ba");
  c.fillStyle = g;
  c.fillRect(0, 0, W, H);
  const kod = "482 917";
  const ayni = yum(oran(t, B.an.kod, B.an.kod + 0.3));
  const hazir = Math.floor(oran(t, a + 0.5, B.an.kod) * 7.01);
  const goster = [...kod].map((k, i) => (i < hazir || k === " " ? k : String(Math.floor(Math.abs(Math.sin((i + 3) * 91.7 + Math.floor(t * 18) * 13.1)) * 10)))).join("");
  const mavi = ayni > 0.5 ? "#0b4ea8" : "#10191b";
  yazi("Windows", W / 2, 300, 34, { hiza: "center", renk: "#3a4c50", kalin: 520, aralik: 0 });
  yazi(goster, W / 2, 500, 200, { hiza: "center", aile: "Martian Mono", kalin: 500, aralik: -0.02, renk: mavi });
  c.fillStyle = "#10191b";
  c.fillRect(W / 2 - 560, ORTA - 1, 1120, 2);
  // Yansıma, kodlar tutunca doğrulur.
  c.save();
  c.translate(W / 2, ORTA + 112);
  c.scale(1, kar(-1, 1, ayni) || 0.01);
  yazi(goster, 0, 72, 200, { hiza: "center", aile: "Martian Mono", kalin: 500, aralik: -0.02, renk: mavi, alfa: kar(0.4, 1, ayni) });
  c.restore();
  yazi("Mac", W / 2, 806, 34, { hiza: "center", renk: "#3a4c50", kalin: 520, aralik: 0 });
  // Üstü çizilen iki söz.
  if (B.dil === "cift") {
    // Bulut ve hesap simgeleri, üstleri çizili.
    [[190, 0.06], [W - 190, 0.22]].forEach(([x, o], i) => {
      const bas = a + (b - a) * o, p = cik(oran(t, bas, bas + 0.35)), k = cik(oran(t, bas + 0.3, bas + 0.6));
      c.save();
      c.globalAlpha = p;
      c.translate(x, 165);
      c.strokeStyle = "#10191b";
      c.lineWidth = 11;
      c.lineCap = c.lineJoin = "round";
      c.beginPath();
      if (i) { c.arc(0, -26, 26, 0, 7); c.moveTo(-50, 56); c.bezierCurveTo(-46, 4, 46, 4, 50, 56); c.closePath(); }
      else { c.moveTo(-44, 42); c.bezierCurveTo(-92, 42, -84, -22, -44, -18); c.bezierCurveTo(-36, -70, 40, -66, 42, -16); c.bezierCurveTo(92, -20, 88, 42, 46, 42); c.closePath(); }
      c.stroke();
      if (k > 0) { c.strokeStyle = "#c2371f"; c.lineWidth = 13; c.beginPath(); c.moveTo(-76, 66); c.lineTo(-76 + 152 * k, 66 - 140 * k); c.stroke(); }
      c.restore();
    });
  }
  const yok = B.dil === "cift" ? [] : [[soz("Bulut", "Cloud"), 0.06], [soz("Hesap", "Account"), 0.22]];
  yok.forEach(([m, o], i) => {
    const bas = a + (b - a) * o, p = cik(oran(t, bas, bas + 0.35));
    const x = i ? W - 130 : 130;
    c.font = '640 84px "Bricolage Grotesque"';
    c.letterSpacing = `${84 * -0.035}px`;
    const w = c.measureText(m).width;
    c.letterSpacing = "0px";
    yazi(m, x, 190, 84, { hiza: i ? "right" : "left", renk: "#10191b", alfa: p });
    c.fillStyle = "#c2371f";
    c.fillRect(i ? x - w - 8 : x - 8, 158, (w + 16) * cik(oran(t, bas + 0.3, bas + 0.6)), 10);
  });
  const q = cik(oran(t, B.an.kod + 0.15, B.an.kod + 0.6));
  yazi("AES-256-GCM", W / 2, 190, 46, { hiza: "center", aile: "Martian Mono", kalin: 500, renk: "#0b4ea8", aralik: -0.02, alfa: q });
}

// ------------------------------------------------------------------ Altyazı ve kare
function altyazi(t, koyu) {
  const s = B.soz.find(([a, b]) => t >= a - 0.08 && t <= b + 0.12);
  if (!s) return;
  const boy = 38;
  c.save();
  c.globalAlpha = sinir(Math.min((t - s[0] + 0.08) / 0.15, (s[1] + 0.12 - t) / 0.12));
  c.font = `520 ${boy}px "Bricolage Grotesque"`;
  const w = c.measureText(s[2]).width + 56;
  const y = koyu;
  kutu(W / 2 - w / 2, y - 45, w, 66, 14, "rgba(6,9,10,.78)");
  yazi(s[2], W / 2, y, boy, { hiza: "center", renk: "#fff", kalin: 520, aralik: 0 });
  c.restore();
}

function ciz(t) {
  const s = B.sahne, gecis = 0.45;
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = 1;
  if (t < s[1] + gecis) oda(t);
  if (t >= s[1] && t < s[2] + gecis) acil(oran(t, s[1], s[1] + gecis), () => ad(t, s[1], false));
  if (t >= s[2] && t < s[5] + gecis) acil(oran(t, s[2], s[2] + gecis), () => masaustu(t));
  if (t >= s[5] && t < s[6] + gecis) acil(oran(t, s[5], s[5] + gecis), () => sir(t));
  if (t >= s[6]) acil(oran(t, s[6], s[6] + gecis), () => ad(t, s[6], true));
  // Masaüstünde altyazı üstte durur: görev çubuğu anlatılıyor.
  if (!window.film.sozsuz) altyazi(t, t >= s[2] && t < s[5] ? 84 : 1010);
  const karart = Math.max(1 - t / 0.5, (t - B.sure + 0.6) / 0.6);
  if (karart > 0) { c.fillStyle = `rgba(0,0,0,${sinir(karart)})`; c.fillRect(0, 0, W, H); }
}

async function hazirla(bilgi) {
  B = bilgi;
  const ornek = "AYNAaynağüşıöçİĞÜŞÖÇ0123456789";
  const yuzler = await Promise.all(['440 40px "Bricolage Grotesque"', '520 40px "Bricolage Grotesque"', '640 40px "Bricolage Grotesque"', '700 40px "Bricolage Grotesque"', '400 40px "Martian Mono"', '500 40px "Martian Mono"'].map((f) => document.fonts.load(f, ornek)));
  return yuzler.every((y) => y.length > 0);
}

// sozsuz: altyazısız kareler (önizleme ve paylaşım resmi).
window.film = { hazirla, ciz, tuval, sozsuz: false };
