// Ayna tanıtım sayfası. Kütüphane yok; GitHub'dan yalnız herkese açık sürüm ve değişiklik bilgisi okunur.
"use strict";

const $ = (s, kok = document) => kok.querySelector(s);
const $$ = (s, kok = document) => [...kok.querySelectorAll(s)];
const sakin = matchMedia("(prefers-reduced-motion: reduce)").matches;
const REPO = "knutolof06/ayna-merkezi";

// ------------------------------------------------------------------ Dil
const BASLIK = { tr: "Ayna: Windows'ta Mac'in yansıması", en: "Ayna: your Mac, mirrored on Windows" };
let dil = document.documentElement.dataset.dil;
const soz = (tr, en) => (dil === "tr" ? tr : en);

function dilSec(yeni) {
  dil = yeni;
  document.documentElement.lang = yeni;
  document.documentElement.dataset.dil = yeni;
  document.title = BASLIK[yeni];
  const v = $("#video");
  const kaynak = `media/ayna-${yeni}.mp4`;
  if (v.getAttribute("src") !== kaynak) {
    v.pause();
    v.poster = `media/ayna-${yeni}.jpg`;
    v.src = kaynak;
  }
  saat();
  tarihler();
  duyurYaz();
}

$("#dil").addEventListener("click", () => {
  dilSec(dil === "tr" ? "en" : "tr");
  try { localStorage.setItem("dil", dil); } catch { /* önemli değil */ }
});

function saat() {
  const t = new Date().toLocaleTimeString(dil, { hour: "2-digit", minute: "2-digit" });
  for (const e of $$("time.saat")) e.textContent = t;
}

// ------------------------------------------------------------------ Oda: fener ve iki imleç
// Işığa girince beliren izler: üstte Windows'taki adı, altta Mac'teki karşılığı (Ctrl → ⌘, Alt → ⌥).
const IZLER = [
  [8, 30, "C:\\Users", "~/"], [17, 62, "Ctrl + C", "⌘ C"], [27, 22, "Explorer", "Finder"], [39, 40, "Ctrl + Z", "⌘ Z"],
  [52, 20, "Alt", "⌥"], [63, 42, "Ctrl + F", "⌘ F"], [73, 24, "Taskbar", "Dock"], [84, 58, "Delete", "⌘ ⌫"], [90, 32, "Ctrl + V", "⌘ V"],
];
const oda = $("#oda");
const yazilar = $$(".yazi.parlak");
const izler = $$(".izler").map((kap) => IZLER.map(([x, y, win, mac]) => {
  const s = document.createElement("span");
  s.textContent = kap.dataset.yan === "0" ? win : mac;
  s.style.left = `${x}%`;
  s.style.top = `${y}%`;
  kap.append(s);
  return s;
}));
let hedef = null;
let yer = { x: innerWidth * 0.3, y: 0 };
let dalga = 10, dalgaYazilan = 0;
let gorunur = true;
// Boyutlar yalnız değişince okunur: her karede yerleşim hesabı yapılmasın.
let olcu = null;
function olc() {
  const h = $(".yari").offsetHeight, svg = yazilar[0], r = svg.getBoundingClientRect(), w = oda.clientWidth;
  olcu = { w, h, sol: (w - r.width) / 2, ust: h - r.height - parseFloat(getComputedStyle(svg).bottom), menzil: Math.max(innerWidth, innerHeight) * 0.256 };
}
addEventListener("resize", () => { olc(); if (sakin) aydinlat(olcu.w * 0.5, olcu.h * 0.75); });

/** Ekrandaki nokta her iki yarının yerel noktasına çevrilir: çizgiye uzaklık aynıdır. */
function aydinlat(x, y) {
  const { w, h, sol, ust, menzil } = olcu;
  const yerel = h - Math.abs(y - h);
  oda.style.setProperty("--x", `${x}px`);
  oda.style.setProperty("--y", `${yerel}px`);
  for (const s of yazilar) {
    s.style.setProperty("--mx", `${x - sol}px`);
    s.style.setProperty("--my", `${yerel - ust}px`);
  }
  IZLER.forEach(([ix, iy], i) => {
    const d = Math.hypot((ix / 100) * w + 30 - x, (iy / 100) * h - yerel);
    const p = Math.max(0, 1 - d / menzil);
    for (const taraf of izler) taraf[i].style.opacity = (p * p * 1.5).toFixed(3);
  });
}

function kare(zaman) {
  if (gorunur) {
    let gx, gy;
    if (hedef) {
      [gx, gy] = hedef;
    } else {
      // Kimse dokunmuyorken fener kendi gezer, arada çizgiyi geçer.
      const t = zaman / 1000;
      gx = olcu.w * (0.5 + 0.36 * Math.sin(t * 0.55 - 0.9));
      gy = olcu.h * (0.82 + 0.5 * Math.sin(t * 0.83));
    }
    const k = hedef ? 0.28 : 0.06;
    const dx = gx - yer.x, dy = gy - yer.y;
    yer = { x: yer.x + dx * k, y: yer.y + dy * k };
    aydinlat(yer.x, yer.y);
    // Hızlı geçen imleç yansımayı dalgalandırır.
    const istek = 7 + Math.min(46, Math.hypot(dx, dy) * k * 1.5);
    dalga += (istek - dalga) * (istek > dalga ? 0.25 : 0.04);
    if (Math.abs(dalga - dalgaYazilan) > 0.4) $("#dalga-boyu").setAttribute("scale", (dalgaYazilan = dalga).toFixed(1));
  }
  requestAnimationFrame(kare);
}

oda.addEventListener("pointermove", (e) => {
  if (sakin || e.pointerType === "touch") return;
  const r = oda.getBoundingClientRect();
  oda.classList.add("fener");
  hedef = [e.clientX - r.left, e.clientY - r.top];
});
oda.addEventListener("pointerleave", () => { hedef = null; oda.classList.remove("fener"); });
new IntersectionObserver(([e]) => { gorunur = e.isIntersecting; }).observe(oda);

// ------------------------------------------------------------------ Dene: görev çubuğu ve pencere
const masa = $("#masa"), pencere = $("#pencere"), dosya = $("#dosya"), simgeler = $$(".simge");
let sonDuyuru = ["", ""];
function duyurYaz() { $("#duyuru").textContent = soz(...sonDuyuru); }
const duyur = (tr, en) => { sonDuyuru = [tr, en]; duyurYaz(); };
let dokunuldu = false;

function ac(tur) {
  const acikti = pencere.classList.contains("acik") && pencere.dataset.tur === tur;
  if (acikti) { kapat(); return; }
  pencere.dataset.tur = tur;
  pencere.classList.add("acik");
  for (const s of simgeler) {
    s.setAttribute("aria-pressed", String(s.dataset.ac === tur));
    s.classList.remove("cagir");
  }
}

function kapat() {
  // Odak gizlenen düğmede kaybolmasın.
  if (pencere.contains(document.activeElement)) simgeler.find((s) => s.dataset.ac === pencere.dataset.tur)?.focus();
  pencere.classList.remove("acik", "tam");
  masa.classList.remove("tam-acik");
  for (const s of simgeler) s.setAttribute("aria-pressed", "false");
}

for (const s of simgeler) {
  s.setAttribute("aria-pressed", "false");
  s.addEventListener("click", () => { dokunuldu = true; duyur("", ""); ac(s.dataset.ac); });
}
$("#kose").addEventListener("click", (e) => {
  const is = e.target.closest("button")?.dataset.is;
  if (is === "tam") masa.classList.toggle("tam-acik", pencere.classList.toggle("tam"));
  else if (is) kapat();
});

// Köşe düğmeleri uygulamadaki gibi: imleç yaklaştıkça karanlıktan çıkar.
masa.addEventListener("pointermove", (e) => {
  for (const b of $$("#kose button")) {
    const r = b.getBoundingClientRect();
    const d = Math.hypot(e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2);
    const t = Math.min(1, Math.max(0, 1 - d / 150));
    b.style.setProperty("--p", (t * t * (3 - 2 * t)).toFixed(2));
  }
});

// Dosyayı Mac penceresine sürükleme.
let tut = null;
let surundu = false;
dosya.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  surundu = false;
  tut = { x: e.clientX, y: e.clientY };
  dosya.setPointerCapture(e.pointerId);
  dosya.classList.add("tasiniyor");
  dosya.classList.remove("donuyor");
});
dosya.addEventListener("pointermove", (e) => {
  if (!tut) return;
  surundu ||= Math.hypot(e.clientX - tut.x, e.clientY - tut.y) > 6;
  dosya.style.translate = `${e.clientX - tut.x}px ${e.clientY - tut.y}px`;
});
function birak(e) {
  if (!tut) return;
  tut = null;
  dosya.classList.remove("tasiniyor");
  dosya.classList.add("donuyor");
  dosya.style.translate = "";
  const r = pencere.getBoundingClientRect();
  const icinde = e.type === "pointerup" && e.clientX > r.left && e.clientX < r.right && e.clientY > r.top && e.clientY < r.bottom;
  if (surundu && icinde && pencere.classList.contains("acik")) tasi();
}
dosya.addEventListener("pointerup", birak);
dosya.addEventListener("pointercancel", birak);
dosya.addEventListener("lostpointercapture", birak);
// Klavye, ekran okuyucu ve düz tıklamayla da taşınır.
dosya.addEventListener("click", () => {
  if (surundu) { surundu = false; return; }
  if (!pencere.classList.contains("acik")) ac("mac");
  tasi();
});

function tasi() {
  dokunuldu = true;
  if (pencere.dataset.tur === "mac") {
    $("#liste .yeni")?.remove();
    const li = document.createElement("li");
    li.className = "yeni";
    li.append(...$$("span", dosya).map((s) => s.cloneNode(true)));
    $("#liste").prepend(li);
    duyur("Dosya Mac'te, İndirilenler'de.", "The file is on the Mac, in Downloads.");
  } else if (pencere.dataset.tur === "pc") {
    duyur("Dosya öbür bilgisayarda, imlecin altındaki klasörde.", "The file is on the other PC, in the folder under the pointer.");
  } else {
    duyur("Dosya uzak masaüstüne yapıştırıldı.", "The file was pasted on the remote desktop.");
  }
}

// Görününce Mac kendiliğinden bir kez açılır.
new IntersectionObserver(([e], g) => {
  if (!e.isIntersecting) return;
  g.disconnect();
  simgeler[0].classList.add("cagir");
  setTimeout(() => { if (!dokunuldu && !pencere.classList.contains("acik")) ac("mac"); }, sakin ? 0 : 900);
}, { threshold: 0.45 }).observe(masa);

// ------------------------------------------------------------------ Sır: iki ekranda aynı altı rakam
const kodlar = $(".kodlar"), ciktilar = $$("output", kodlar);
const bicim = (n) => n.slice(0, 3) + " " + n.slice(3);
const rastgele = () => String(Math.floor(Math.random() * 1e6)).padStart(6, "0");
let kodSayaci = 0;

function kodGoster() {
  const benim = ++kodSayaci;
  const kod = rastgele();
  kodlar.classList.remove("ayni");
  let adim = sakin ? 24 : 0;
  const don = () => {
    if (benim !== kodSayaci) return;
    const hazir = Math.floor(adim / 4);
    ciktilar.forEach((o) => { o.textContent = bicim(kod.slice(0, hazir) + rastgele().slice(hazir)); });
    if (adim++ < 24) setTimeout(don, 60);
    else kodlar.classList.add("ayni");
  };
  don();
}
let kodTekrar = 0;
new IntersectionObserver(([e]) => {
  clearInterval(kodTekrar);
  if (!e.isIntersecting) return;
  kodGoster();
  if (!sakin) kodTekrar = setInterval(kodGoster, 6500);
}, { threshold: 0.5 }).observe(kodlar);

// ------------------------------------------------------------------ GitHub'dan canlı bilgi
const ZAMANLAR = [];
function tarihler() {
  const b = new Intl.DateTimeFormat(dil, { day: "numeric", month: "long" });
  for (const [e, t] of ZAMANLAR) { e.textContent = b.format(t); e.dateTime = t.toISOString(); }
}

async function github() {
  const oku = async (yol) => {
    const y = await fetch(`https://api.github.com/repos/${REPO}/${yol}`, { headers: { Accept: "application/vnd.github+json" } });
    if (!y.ok) throw new Error(String(y.status));
    return y.json();
  };
  const [surum, isler] = await Promise.all([oku("releases/latest"), oku("commits?per_page=30")]);
  $("#surum").textContent = surum.tag_name;
  ZAMANLAR.push([$("#tarih"), new Date(surum.published_at)]);
  // Yalnız kullanıcıyı ilgilendirenler: yeni özellikler ve düzeltmeler.
  const onemli = isler.map((i) => [i, /^(feat|fix|perf)(\([^)]*\))?:\s*(.+)/.exec(i.commit.message.split("\n")[0])]).filter((x) => x[1]).slice(0, 5);
  for (const [i, m] of onemli) {
    const li = document.createElement("li"), a = document.createElement("a"), s = document.createElement("span"), t = document.createElement("time");
    a.href = `https://github.com/${REPO}/commit/${encodeURIComponent(i.sha)}`;
    s.lang = "en-US";
    s.textContent = m[3][0].toUpperCase() + m[3].slice(1);
    ZAMANLAR.push([t, new Date(i.commit.committer.date)]);
    a.append(s, t);
    li.append(a);
    $("#degisiklikler").append(li);
  }
  tarihler();
  $("#canli").hidden = false;
}

dilSec(dil);
setInterval(saat, 20000);
// Ulaşılamazsa (sınır, çevrimdışı) bölüm gizli kalır; indirme bağlantıları zaten son sürümü gösterir.
github().catch(() => {});
olc();
if (sakin) aydinlat(olcu.w * 0.5, olcu.h * 0.75);
else requestAnimationFrame(kare);
