// Dil, sayfa boyanmadan önce seçilir (yoksa Türkçe tarayıcıda önce İngilizce görünürdü).
"use strict";
(() => {
  let kayitli = null;
  try { kayitli = localStorage.getItem("dil"); } catch { /* depolama kapalı */ }
  const istenen = new URLSearchParams(location.search).get("dil") || kayitli || (navigator.language || "").slice(0, 2);
  const dil = istenen === "tr" ? "tr" : "en";
  document.documentElement.lang = dil;
  document.documentElement.dataset.dil = dil;
})();
