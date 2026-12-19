// Kareleri ve sesi tarayıcının kendi kodlayıcılarıyla (WebCodecs: H.264 + AAC) sıkıştırıp MP4 yazar. Dış araç gerekmez.
"use strict";

const FPS = 30;
const b32 = (...n) => n.flatMap((x) => [(x >>> 24) & 255, (x >>> 16) & 255, (x >>> 8) & 255, x & 255]);
const b16 = (...n) => n.flatMap((x) => [(x >>> 8) & 255, x & 255]);
const metin = (s) => [...s].map((k) => k.charCodeAt(0));

function kutula(ad, ...ic) {
  const dizi = ic.map((x) => (x instanceof Uint8Array ? x : Uint8Array.from(x)));
  const boy = 8 + dizi.reduce((a, x) => a + x.length, 0);
  const cikti = new Uint8Array(boy);
  cikti.set(b32(boy));
  cikti.set(metin(ad), 4);
  let i = 8;
  for (const x of dizi) { cikti.set(x, i); i += x.length; }
  return cikti;
}

const MATRIS = b32(0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000);

/** iz: { tur, olcek, parcalar: [{ veri, sure, anahtar }], ornek: Uint8Array (stsd girdisi), en, boy, ilkAtla } */
function iz(no, z, konumlar) {
  const toplam = z.parcalar.reduce((a, p) => a + p.sure, 0);
  const gorunen = toplam - (z.ilkAtla || 0);
  const sn = (x) => Math.round((x * 1000) / z.olcek);
  const stts = [];
  for (const p of z.parcalar) {
    const son = stts[stts.length - 1];
    if (son && son[1] === p.sure) son[0]++;
    else stts.push([1, p.sure]);
  }
  const anahtarlar = z.parcalar.flatMap((p, i) => (p.anahtar ? [i + 1] : []));
  const video = z.tur === "vide";
  return kutula("trak",
    kutula("tkhd", b32(3, 0, 0, no, 0, sn(gorunen), 0, 0), b16(0, 0, video ? 0 : 0x100, 0), MATRIS, b32((z.en || 0) << 16, (z.boy || 0) << 16)),
    kutula("edts", kutula("elst", b32(0, 1, sn(gorunen), z.ilkAtla || 0), b16(1, 0))),
    kutula("mdia",
      kutula("mdhd", b32(0, 0, 0, z.olcek, toplam), b16(0x55c4, 0)),
      kutula("hdlr", b32(0, 0), metin(z.tur), b32(0, 0, 0), metin("Ayna\0")),
      kutula("minf",
        video ? kutula("vmhd", b32(1), b16(0, 0, 0, 0)) : kutula("smhd", b32(0), b16(0, 0)),
        kutula("dinf", kutula("dref", b32(0, 1), kutula("url ", b32(1)))),
        kutula("stbl",
          kutula("stsd", b32(0, 1), z.ornek),
          kutula("stts", b32(0, stts.length, ...stts.flat())),
          ...(video ? [kutula("stss", b32(0, anahtarlar.length, ...anahtarlar))] : []),
          kutula("stsc", b32(0, 1, 1, 1, 1)),
          kutula("stsz", b32(0, 0, z.parcalar.length, ...z.parcalar.map((p) => p.veri.length))),
          kutula("stco", b32(0, konumlar.length, ...konumlar))))));
}

function mp4(izler) {
  // Parçalar zamana göre iç içe: indirirken oynatılabilsin.
  const sira = izler.flatMap((z, k) => { let t = 0; return z.parcalar.map((p, i) => { const o = { k, i, t: t / z.olcek, p }; t += p.sure; return o; }); }).sort((a, b) => a.t - b.t || a.k - b.k);
  const ftyp = kutula("ftyp", metin("isom"), b32(0x200), metin("isomiso2avc1mp41"));
  const sure = Math.max(...izler.map((z) => Math.round(((z.parcalar.reduce((a, p) => a + p.sure, 0) - (z.ilkAtla || 0)) * 1000) / z.olcek)));
  const bas = (konum) => kutula("moov",
    kutula("mvhd", b32(0, 0, 0, 1000, sure, 0x10000), b16(0x100, 0), b32(0, 0), MATRIS, b32(0, 0, 0, 0, 0, 0, izler.length + 1)),
    ...izler.map((z, k) => iz(k + 1, z, konum[k])));
  const sifir = izler.map((z) => z.parcalar.map(() => 0));
  let yer = ftyp.length + bas(sifir).length + 8;
  for (const o of sira) { sifir[o.k][o.i] = yer; yer += o.p.veri.length; }
  return new Blob([ftyp, bas(sifir), kutula("mdat", ...sira.map((o) => o.p.veri))], { type: "video/mp4" });
}

function avc1(en, boy, avcC) {
  return kutula("avc1", b32(0), b16(0, 1), b32(0, 0, 0, 0), b16(en, boy), b32(0x480000, 0x480000, 0), b16(1), new Uint8Array(32), b16(24, 0xffff), kutula("avcC", avcC),
    kutula("colr", metin("nclx"), b16(1, 1, 1), [0]));
}

function mp4a(hz, asc, hizi) {
  const ic = [0x05, asc.length, ...asc];
  const dcd = [0x04, 13 + ic.length, 0x40, 0x15, 0, 0, 0, ...b32(hizi, hizi), ...ic];
  const es = [0x03, 3 + dcd.length + 3, 0, 1, 0, ...dcd, 0x06, 1, 2];
  return kutula("mp4a", b32(0), b16(0, 1), b32(0, 0), b16(2, 16, 0, 0), b32((hz << 16) >>> 0), kutula("esds", b32(0), es));
}

async function filmiYap(bilgi, wav, hiz) {
  if (!(await window.film.hazirla(bilgi))) throw new Error("yazı tipi yüklenemedi");
  // --- Görüntü
  const kareler = [];
  let avcC = null, hata = null;
  const ve = new VideoEncoder({
    output: (p, m) => { if (m?.decoderConfig?.description) avcC = new Uint8Array(m.decoderConfig.description); const v = new Uint8Array(p.byteLength); p.copyTo(v); kareler.push({ veri: v, sure: 1, anahtar: p.type === "key" }); },
    error: (e) => { hata = e; },
  });
  ve.configure({ codec: "avc1.640028", width: 1920, height: 1080, bitrate: hiz, bitrateMode: "variable", framerate: FPS, latencyMode: "quality", avc: { format: "avc" }, hardwareAcceleration: "prefer-software" });
  const n = Math.round(bilgi.sure * FPS);
  for (let i = 0; i < n; i++) {
    if (hata) throw hata;
    window.film.ciz(i / FPS);
    const k = new VideoFrame(window.film.tuval, { timestamp: Math.round((i * 1e6) / FPS), duration: Math.round(1e6 / FPS) });
    ve.encode(k, { keyFrame: i % 90 === 0 });
    k.close();
    while (ve.encodeQueueSize > 6) await new Promise((r) => setTimeout(r, 4));
  }
  await ve.flush();
  // --- Ses
  const ses = await new OfflineAudioContext(2, 48000, 48000).decodeAudioData(await (await fetch(wav)).arrayBuffer());
  const paketler = [];
  let asc = null;
  const ae = new AudioEncoder({
    output: (p, m) => { if (m?.decoderConfig?.description) asc = new Uint8Array(m.decoderConfig.description); const v = new Uint8Array(p.byteLength); p.copyTo(v); paketler.push({ veri: v, sure: 1024 }); },
    error: (e) => { hata = e; },
  });
  ae.configure({ codec: "mp4a.40.2", sampleRate: 48000, numberOfChannels: 2, bitrate: 160000 });
  for (let i = 0; i < ses.length; i += 4800) {
    const boy = Math.min(4800, ses.length - i), v = new Float32Array(boy * 2);
    v.set(ses.getChannelData(0).subarray(i, i + boy));
    v.set(ses.getChannelData(1).subarray(i, i + boy), boy);
    const d = new AudioData({ format: "f32-planar", sampleRate: 48000, numberOfFrames: boy, numberOfChannels: 2, timestamp: Math.round((i * 1e6) / 48000), data: v });
    ae.encode(d);
    d.close();
  }
  await ae.flush();
  if (hata) throw hata;
  if (kareler.length !== n || !avcC || !asc) throw new Error(`eksik: ${kareler.length}/${n} kare`);
  return mp4([
    { tur: "vide", olcek: FPS, parcalar: kareler, ornek: avc1(1920, 1080, avcC), en: 1920, boy: 1080 },
    { tur: "soun", olcek: 48000, parcalar: paketler, ornek: mp4a(48000, asc, 160000) },
  ]);
}
window.filmiYap = filmiYap;
