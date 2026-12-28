/* Interface : thèmes, accueil, bibliothèque, paroles, gestes. Chargé avant le script principal,
   dont il utilise les fonctions globales (state, api, esc, jsArg, artUrl...). */
const ic = (n, c) => `<svg class="ic ${c || ''}" aria-hidden="true"><use href="#i-${n}"/></svg>`;
const store = {
  get: (k, d) => { try { return JSON.parse(localStorage.getItem('app_' + k)) ?? d; } catch { return d; } },
  set: (k, v) => { try { localStorage.setItem('app_' + k, JSON.stringify(v)); } catch {} },
};

/* ---------- Thèmes : un pour le jour, un pour la nuit ---------- */
const THEMES = {
  dark: { defaut: '@@NOM@@', noir: 'Noir profond', nord: 'Nord', catppuccin: 'Catppuccin', rosepine: 'Rosé Pine', tokyo: 'Tokyo Night' },
  light: { clair: 'Clair', latte: 'Latte', aube: 'Aube' },
};
const look = Object.assign({ mode: 'dark', dark: 'defaut', light: 'clair', tint: true }, store.get('look', {}));
const darkQuery = matchMedia('(prefers-color-scheme: dark)');
function applyLook() {
  const side = look.mode === 'system' ? (darkQuery.matches ? 'dark' : 'light') : look.mode;
  const name = THEMES[side][look[side]] ? look[side] : Object.keys(THEMES[side])[0];
  document.documentElement.dataset.theme = name;
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
}
darkQuery.addEventListener('change', applyLook);
applyLook();
function setLook(key, value) {
  if (key === 'theme') { const side = THEMES.dark[value] ? 'dark' : 'light'; look[side] = value; if (look.mode !== 'system') look.mode = side; }
  else look[key] = value;
  store.set('look', look);
  applyLook(); refreshTint();
  if (state.view === 'settings') renderSettings();
}

/* ---------- Couleur tirée de la pochette ---------- */
const tints = new Map();
function coverColor(src) {
  if (tints.has(src)) return tints.get(src);
  const job = new Promise(done => {
    const im = new Image();
    im.onload = () => {
      try {
        const c = document.createElement('canvas'); c.width = c.height = 16;
        const g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(im, 0, 0, 16, 16);
        const d = g.getImageData(0, 0, 16, 16).data; let r = 0, v = 0, b = 0, w = 0;
        for (let i = 0; i < d.length; i += 4) {
          const mx = Math.max(d[i], d[i+1], d[i+2]), mn = Math.min(d[i], d[i+1], d[i+2]), k = 8 + (mx - mn);
          r += d[i] * k; v += d[i+1] * k; b += d[i+2] * k; w += k;
        }
        done(`rgb(${Math.round(r / w)} ${Math.round(v / w)} ${Math.round(b / w)})`);
      } catch { done('transparent'); }
    };
    im.onerror = () => done('transparent');
    if (new URL(src, location.origin).origin !== location.origin) im.crossOrigin = 'anonymous';
    im.src = src;
  });
  tints.set(src, job);
  return job;
}
async function tintElement(el, src) {
  if (!el) return;
  const wanted = look.tint && src && !src.endsWith('/logo.png') ? src : '';
  el.dataset.tint = wanted;
  const color = wanted ? await coverColor(wanted) : 'transparent';
  if (el.dataset.tint === wanted) el.style.setProperty('--tint', color);
}
function refreshTint() {
  tintElement(document.querySelector('.main-wrap'), document.querySelector('#mainView .pl-cover')?.src);
  const cur = state.playQueue[state.playIdx]?.cover;
  for (const s of ['.player', '#npOverlay', '#panel']) tintElement(document.querySelector(s), cur ? new URL(cur, location.origin).href : '');
}

/* ---------- Derniers albums et playlists ouverts pour écouter ---------- */
function rememberContext(c) {
  const key = 'recent_' + state.user;
  store.set(key, [c, ...store.get(key, []).filter(x => x.k !== c.k)].slice(0, 12));
}
function playContext() {
  if (state.view === 'playlist' && state.currentPlaylistObj) {
    const p = state.currentPlaylistObj;
    rememberContext({ k: 'p' + p.id, type: 'playlist', id: p.id });
  } else if (state.view === 'album' && state.albumHead?.title) {
    const a = state.albumHead;
    rememberContext({ k: 'a' + a.artist + a.title, type: 'album', artist: a.artist, name: a.title, cover: a.cover });
  }
}

/* ---------- Accueil ---------- */
const albumCard = a => `<div class="card" role="button" tabindex="0" onclick="openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})">
  <img class="card-img" src="${artUrl(a.coverArt || a.id)}" loading="lazy" alt="" /><div class="card-title">${esc(a.name)}</div><div class="card-sub">${esc(a.artist)}</div></div>`;
const plCard = p => `<div class="card" role="button" tabindex="0" onclick="openPlaylist(${jsArg(p.id)})">
  <img class="card-img" src="${esc(plCoverUrl(p))}" loading="lazy" alt="" /><div class="card-title">${esc(p.name)}</div><div class="card-sub">${p.songCount || 0} titres</div></div>`;
function renderHome(banner) {
  const h = new Date().getHours();
  const hello = h < 5 ? 'Bonne nuit' : h < 18 ? 'Bonjour' : 'Bonsoir';
  const tiles = [], seen = new Set();
  const push = (k, html) => { if (!seen.has(k) && tiles.length < 7) { seen.add(k); tiles.push(html); } };
  const tile = (img, name, act) => `<button class="tile" onclick="${act}"><img src="${esc(img)}" alt="" /><span>${esc(name)}</span></button>`;
  for (const c of store.get('recent_' + state.user, [])) {
    if (c.type === 'playlist') { const p = state.playlists.find(x => x.id === c.id); if (p) push(c.k, tile(plCoverUrl(p), p.name, `openPlaylist(${jsArg(p.id)})`)); }
    else push(c.k, tile(c.cover, c.name, `openAlbumByName(${jsArg(c.artist)},${jsArg(c.name)})`));
  }
  for (const p of state.playlists) push('p' + p.id, tile(plCoverUrl(p), p.name, `openPlaylist(${jsArg(p.id)})`));
  for (const a of state.homeAlbums) push('a' + a.artist + a.name, tile(artUrl(a.coverArt || a.id), a.name, `openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})`));
  const songs = state.homeSongs.slice(0, 12);
  setTL('home', songs, 'nd');
  return `<h1>${hello}${state.user ? ', ' + esc(state.user) : ''}</h1>${banner}
    <div class="tiles"><button class="tile" onclick="playPersonalMix()"><span class="lib-ico" style="display:grid">${ic('play', 'f')}</span><span>Mix pour toi</span></button>${tiles.join('')}</div>
    ${songs.length || state.homeAlbums.length ? '' : `<div class="box" style="margin-top:20px"><strong>Ta bibliothèque est vide.</strong><p style="color:var(--muted);margin:6px 0 14px">Envoie des fichiers depuis cet appareil${state.isAdmin ? ', ou copie-les dans le dossier de musique du serveur' : ''}.</p><button class="btn btn-primary" onclick="state.importMode='upload';nav('import')">Ajouter de la musique</button></div>`}
    <h2><span>Tes playlists</span><button class="btn btn-ghost btn-sm" onclick="openPlaylistModal(null)">${ic('plus')} Créer</button></h2>
    <div class="shelf">${state.playlists.map(plCard).join('') || '<p style="color:var(--muted);padding:12px">Crée ta première playlist ou importes-en une.</p>'}</div>
    ${state.homeAlbums.length ? `<h2><span>Tes albums</span><button class="btn btn-ghost btn-sm" onclick="nav('albums')">Tout voir</button></h2><div class="shelf">${state.homeAlbums.slice(0, 20).map(albumCard).join('')}</div>` : ''}
    ${state.suggestedAlbums.length ? `<h2>À découvrir</h2><div class="shelf">${state.suggestedAlbums.map(a => `<div class="card" role="button" tabindex="0" onclick="openAlbum(${jsArg(a.id)})"><img class="card-img" src="${esc(a.cover)}" loading="lazy" alt="" /><div class="card-title">${esc(a.title)}</div><div class="card-sub">${esc(a.artist)}</div></div>`).join('')}</div>` : ''}
    ${songs.length ? `<h2><span>Derniers titres ajoutés</span><button class="btn btn-ghost btn-sm" onclick="nav('tracks')">Tout voir</button></h2><div class="trk-list">${songs.map((s, i) => trkRow('home', i)).join('')}</div>` : ''}`;
}

/* ---------- Bibliothèque : barre latérale et onglet du téléphone ---------- */
const LIB_KINDS = { playlists: 'Playlists', albums: 'Albums', artists: 'Artistes' };
const lib = { kind: store.get('lib_kind', 'playlists'), q: '' };
if (!LIB_KINDS[lib.kind]) lib.kind = 'playlists';
function libraryArtists() {
  const m = new Map();
  for (const s of state.allLibrarySongs) {
    const name = s.displayAlbumArtist || s.artist || 'Artiste inconnu';
    if (!m.has(name)) m.set(name, { name, n: 0, cover: artUrl(s.id) });
    m.get(name).n++;
  }
  return [...m.values()].sort((a, b) => a.name.localeCompare(b.name, 'fr'));
}
function libRows() {
  const q = lib.q.toLowerCase(), ok = s => !q || s.toLowerCase().includes(q);
  const row = (act, img, a, b, c) => `<button class="lib-row ${c || ''}" title="${esc(a)}" onclick="${act}"><img src="${esc(img)}" loading="lazy" alt="" /><div><b>${esc(a)}</b><small>${esc(b)}</small></div></button>`;
  let out = '';
  if (lib.kind === 'playlists') out = state.playlists.filter(p => ok(p.name)).map(p => row(`openPlaylist(${jsArg(p.id)})`, plCoverUrl(p), p.name, `Playlist · ${p.songCount || 0} titres`, state.view === 'playlist' && state.currentPlaylistObj?.id === p.id ? 'active' : '')).join('');
  else if (lib.kind === 'albums') out = state.homeAlbums.filter(a => ok(a.name + ' ' + a.artist)).map(a => row(`openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})`, artUrl(a.coverArt || a.id), a.name, a.artist)).join('');
  else out = libraryArtists().filter(a => ok(a.name)).map(a => row(`openLocalArtist(${jsArg(a.name)})`, a.cover, a.name, `Artiste · ${a.n} titre${a.n > 1 ? 's' : ''}`, 'round')).join('');
  return out || `<p style="color:var(--muted);padding:14px 10px;font-size:.88rem">Rien ici pour l'instant.</p>`;
}
const libChips = () => Object.entries(LIB_KINDS).map(([k, t]) => `<button class="chip ${lib.kind === k ? 'on' : ''}" onclick="setLibKind('${k}')">${t}</button>`).join('');
function refreshLibrary() {
  const side = document.getElementById('sidebarPlaylists');
  if (side) { side.innerHTML = libRows(); document.getElementById('sideChips').innerHTML = libChips(); }
  const page = document.getElementById('libPage');
  if (page) { page.innerHTML = libRows(); document.getElementById('pageChips').innerHTML = libChips(); }
}
async function setLibKind(k) {
  lib.kind = k; store.set('lib_kind', k);
  if (k === 'artists' && !state.allLibrarySongs.length) await ensureLibrarySongs().catch(() => {});
  refreshLibrary();
}
function renderLibrary() {
  document.getElementById('mainView').innerHTML = `<h1>Bibliothèque</h1>
    <div class="chips" id="pageChips"></div>
    <div class="chips"><button class="chip" onclick="nav('tracks')">${ic('music')} Titres</button><button class="chip only-podcasts" onclick="nav('podcasts')">${ic('mic')} Podcasts</button><button class="chip" onclick="nav('offline')">${ic('down')} Hors ligne</button><button class="chip" onclick="nav('import')">${ic('imp')} Importer</button><button class="chip" onclick="openPlaylistModal(null)">${ic('plus')} Créer</button></div>
    <input class="input" style="width:100%;margin:8px 0" placeholder="Filtrer la bibliothèque" value="${esc(lib.q)}" oninput="lib.q=this.value;document.getElementById('libPage').innerHTML=libRows()" />
    <div id="libPage"></div>`;
  setLibKind(lib.kind);
}
async function openLocalArtist(name, skipPush) {
  state.view = 'localartist';
  const serial = pushRoute(`bibliotheque/${encodeURIComponent(name)}`, { view: 'localartist', name }, skipPush);
  try { if (!state.allLibrarySongs.length) await ensureLibrarySongs(); } catch { if (serial === viewSerial) pageError(); return; }
  if (serial !== viewSerial) return;
  const songs = state.allLibrarySongs.filter(s => (s.displayAlbumArtist || s.artist) === name || s.artist === name);
  const albums = new Map(songs.map(s => [s.album, { name: s.album, artist: name, id: s.id }]));
  setTL('lart', songs, 'nd');
  document.getElementById('mainView').innerHTML = `<div class="pl-hero"><img class="pl-cover" style="border-radius:50%" src="${artUrl(songs[0]?.id)}" alt="" /><div class="pl-meta"><div class="pl-badge">Artiste</div><div class="pl-title">${esc(name)}</div>
    <div class="pl-desc">${songs.length} titre${songs.length > 1 ? 's' : ''} dans ta bibliothèque</div><div class="pl-actions">${songs.length ? `<button class="btn btn-primary" onclick="playRow('lart',0)">${ic('play', 'f')} Lire</button>` : ''}<button class="btn btn-ghost" onclick="searchFor(${jsArg(name)})">${ic('search')} Tout le catalogue</button></div></div></div>
    <div class="trk-list">${songs.map((s, i) => trkRow('lart', i, { num: i + 1 })).join('')}</div><h2>Albums</h2><div class="grid">${[...albums.values()].map(albumCard).join('')}</div>`;
}
function searchFor(q) {
  const top = document.getElementById('topSearch');
  if (top && top.value !== q) top.value = q;
  if (state.view !== 'search') { state.lastSearchQuery = q; nav('search'); }
  const page = document.getElementById('qInput');
  if (page) page.value = q;
  onSearchInput(q);
}

/* ---------- Panneau File / Paroles ---------- */
function openPanel(tab) {
  const p = document.getElementById('panel');
  if (p.classList.contains('open') && p.dataset.tab === tab) return closePanel();
  p.dataset.tab = tab; p.classList.add('open');
  syncPanel();
}
function showPanel(tab) { document.getElementById('panel').dataset.tab = tab; syncPanel(); }
const panelTab = () => { const p = document.getElementById('panel'); return p.classList.contains('open') ? p.dataset.tab : ''; };
function closePanel() { document.getElementById('panel').classList.remove('open'); syncPanel(); }
function syncPanel() {
  const p = document.getElementById('panel'), open = p.classList.contains('open'), tab = p.dataset.tab;
  p.querySelectorAll('[data-tab]').forEach(b => b.classList.toggle('on', b.dataset.tab === tab));
  document.getElementById('btnPlayQueue').classList.toggle('on', open && tab === 'queue');
  document.getElementById('btnLyrics').classList.toggle('on', open && tab === 'lyrics');
  document.getElementById('playQueueBody').style.display = tab === 'queue' ? '' : 'none';
  document.getElementById('lyricsBody').style.display = tab === 'lyrics' ? '' : 'none';
  if (open && tab === 'queue') renderPlayQueueBody();
  if (open && tab === 'lyrics') loadLyrics();
}

/* ---------- Paroles ---------- */
const lyr = { key: '', lines: [], at: -1, touched: 0 };
const lyricsVisible = () => (document.getElementById('panel').classList.contains('open') && document.getElementById('panel').dataset.tab === 'lyrics')
  || (document.getElementById('npOverlay').classList.contains('open') && innerWidth >= 1000);
function parseLrc(t) {
  const out = [];
  for (const l of String(t || '').split('\n')) {
    const stamps = [...l.matchAll(/\[(\d+):(\d+(?:\.\d+)?)\]/g)];
    const text = l.replace(/\[[^\]]*\]/g, '').trim();
    for (const m of stamps) out.push({ t: +m[1] * 60 + +m[2], text });
  }
  return out.sort((a, b) => a.t - b.t);
}
async function loadLyrics() {
  const cur = state.playQueue[state.playIdx];
  const boxes = [document.getElementById('lyricsBody'), document.getElementById('npLyrics')];
  const show = html => boxes.forEach(b => { b.innerHTML = html; b.scrollTop = 0; });
  const key = cur ? cur.id : '';
  if (key && key === lyr.key) return;
  Object.assign(lyr, { key, lines: [], at: -1 });
  if (!cur || cur.type === 'podcast') return show('<p class="ly-empty">Lance un titre pour voir ses paroles.</p>');
  show('<p class="ly-empty">Recherche des paroles...</p>');
  try {
    const r = await api(`/api/lyrics?artist=${encodeURIComponent(cur.artist)}&title=${encodeURIComponent(cur.title)}&duration=${cur.duration || 0}`);
    if (lyr.key !== key) return;
    lyr.lines = parseLrc(r.synced);
    if (lyr.lines.length) show(`<div class="ly sync">${lyr.lines.map((l, i) => `<p data-i="${i}" onclick="audio.currentTime=${l.t}">${esc(l.text) || '♪'}</p>`).join('')}</div>`);
    else if (r.plain) show(`<div class="ly plain">${esc(r.plain)}</div>`);
    else show(`<p class="ly-empty">${r.instrumental ? 'Titre instrumental.' : 'Pas de paroles trouvées pour ce titre.'}</p>`);
  } catch { if (lyr.key === key) { lyr.key = ''; show('<p class="ly-empty">Paroles indisponibles pour le moment.</p>'); } }
}
function tickLyrics() {
  if (!lyr.lines.length || !lyricsVisible()) return;
  const t = audio.currentTime + 0.25;
  let i = lyr.lines.length - 1;
  while (i >= 0 && lyr.lines[i].t > t) i--;
  if (i === lyr.at) return;
  lyr.at = i;
  for (const id of ['lyricsBody', 'npLyrics']) {
    const box = document.getElementById(id);
    box.querySelector('p.on')?.classList.remove('on');
    const p = box.querySelector(`p[data-i="${i}"]`);
    if (!p) continue;
    p.classList.add('on');
    if (box.offsetParent && Date.now() - lyr.touched > 4000) box.scrollTo({ top: p.offsetTop - box.offsetTop - box.clientHeight * 0.35, behavior: 'smooth' });
  }
}

/* ---------- Titre en cours, surligné partout ---------- */
function markPlaying() {
  const id = state.playQueue[state.playIdx]?.id;
  document.querySelectorAll('.trk[data-id]').forEach(e => e.classList.toggle('now', !!id && e.dataset.id === id));
}
function onTrackChanged() {
  markPlaying(); refreshTint();
  if (lyricsVisible()) loadLyrics();
  const p = document.getElementById('panel');
  if (p.classList.contains('open') && p.dataset.tab === 'queue') renderPlayQueueBody();
}

/* ---------- Réglages ---------- */
let installPrompt = null;
addEventListener('beforeinstallprompt', e => { e.preventDefault(); installPrompt = e; if (state.view === 'settings') renderSettings(); });
async function installApp() { if (!installPrompt) return; installPrompt.prompt(); await installPrompt.userChoice; installPrompt = null; renderSettings(); }
function renderSettings() {
  const pal = (id, name) => `<button class="pal ${look[THEMES.dark[id] ? 'dark' : 'light'] === id ? 'on' : ''}" data-theme="${id}" onclick="setLook('theme','${id}')"><i></i><span>${name}</span></button>`;
  const installed = matchMedia('(display-mode: standalone)').matches || navigator.standalone;
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Mac/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);
  const how = installed ? '@@NOM@@ est installée sur cet appareil.' : installPrompt ? 'Ouvre @@NOM@@ comme une vraie application.' : ios ? 'Dans Safari : Partager, puis Sur l\'écran d\'accueil.' : 'Menu du navigateur, puis Installer (Safari sur Mac : Fichier, Ajouter au Dock).';
  const row = (t, d, right) => `<div class="set-row"><div>${t}${d ? `<small>${d}</small>` : ''}</div>${right}</div>`;
  const go = (t, d, act) => row(t, d, `<button class="btn btn-ghost btn-sm" onclick="${act}">Ouvrir</button>`);
  document.getElementById('mainView').innerHTML = `<div class="set"><h1>Réglages</h1>
    <h2>Apparence</h2><div class="seg" role="group" aria-label="Mode">${[['system', 'Automatique'], ['light', 'Clair'], ['dark', 'Sombre']].map(([k, t]) => `<button class="${look.mode === k ? 'on' : ''}" onclick="setLook('mode','${k}')">${t}</button>`).join('')}</div>
    <h2>Thème sombre</h2><div class="pals">${Object.entries(THEMES.dark).map(x => pal(...x)).join('')}</div>
    <h2>Thème clair</h2><div class="pals">${Object.entries(THEMES.light).map(x => pal(...x)).join('')}</div>
    <div style="height:14px"></div>${row('Couleurs de la pochette', 'Teinte les pages et le lecteur selon l\'album.', `<input type="checkbox" class="chk" aria-label="Couleurs de la pochette" ${look.tint ? 'checked' : ''} onchange="setLook('tint',this.checked)" />`)}
    <h2>Application</h2>${row('Installer @@NOM@@', how, installPrompt ? `<button class="btn btn-primary btn-sm" onclick="installApp()">Installer</button>` : '')}
    ${go('Musique hors ligne', 'Écoute sans réseau sur cet appareil.', "nav('offline')")}
    <h2>Écoute</h2>${go('Égaliseur', 'Profils sonores et volume homogène.', 'openEqModal()')}${go('Fondu enchaîné', 'Transition entre les titres.', 'openFadeModal()')}${go('Minuteur', 'Arrêt automatique de la lecture.', 'openSleepModal()')}${go('Appareils', 'Continuer sur un autre appareil.', 'openDevicesModal()')}
    <h2>Compte</h2>${row('Session', esc(state.user), '<button class="btn btn-ghost btn-sm" onclick="logout()">Se déconnecter</button>')}${state.account === 'local' ? `<form class="set-row" onsubmit="changePassword(event)" style="flex-wrap:wrap;gap:8px"><input type="text" name="username" autocomplete="username" value="${esc(state.user)}" hidden /><input class="input" type="password" name="current" placeholder="Mot de passe actuel" autocomplete="current-password" required style="min-width:150px" /><input class="input" type="password" name="new" placeholder="Nouveau (8 caractères min.)" autocomplete="new-password" minlength="8" required style="min-width:150px" /><input class="input" type="password" name="again" placeholder="Répéter" autocomplete="new-password" required style="min-width:150px" /><button class="btn btn-ghost btn-sm">Changer</button></form>` : ''}${go('Profil et statistiques', esc(state.user), "nav('profile')")}${go('Importer', 'Playlist Spotify, Apple Music, texte ou fichiers.', "nav('import')")}${state.isAdmin ? go('Sources', 'Soulseek, torrents et podcasts.', "nav('sources')") + go('Administration', 'Comptes, bibliothèque et état des services.', "nav('admin')") : ''}
    <div class="hide-sm"><h2>Raccourcis clavier</h2>${[['Lecture / pause', 'Espace'], ['Titre suivant, précédent', 'N, P'], ['Avancer, reculer de 10 s', '→, ←'], ['Volume', '↑, ↓'], ['Rechercher', '/'], ['File, paroles', 'Q, L'], ['Lecteur plein écran', 'F'], ['Fermer', 'Échap']].map(([a, b]) => row(a, '', `<span>${b.split(', ').map(k => `<kbd>${k}</kbd>`).join(' ')}</span>`)).join('')}</div></div>`;
}

/* ---------- Sources (administrateurs) ---------- */
const SOURCES = {
  slskd: { name: 'Soulseek, avec slskd', what: 'Recherche et télécharge titre par titre.', url: 'http://slskd:5030', key: 'Clé d\'API', keyHelp: 'Dans slskd : fichier de configuration, web.authentication.api_keys.', login: true },
  prowlarr: { name: 'Prowlarr', what: 'Cherche des torrents dans les indexeurs que tu y as choisis. Va avec qBittorrent.', url: 'http://prowlarr:9696', key: 'Clé d\'API', keyHelp: 'Dans Prowlarr : Settings, General, API Key.' },
  qbittorrent: { name: 'qBittorrent', what: 'Télécharge les torrents trouvés par Prowlarr.', url: 'http://qbittorrent:8080', login: true, path: true },
  audiobookshelf: { name: 'Podcasts, avec Audiobookshelf', what: 'Écoute et ajoute des podcasts.', url: 'http://audiobookshelf:80', key: 'Clé d\'API', keyHelp: 'Dans Audiobookshelf : Settings, API Keys.', login: true },
};
const TIER_NAMES = { soulseek: 'Soulseek', torrents: 'Torrents', extra: 'Commande externe' };
let srcCfg = null;
async function renderSources(serial) {
  srcCfg = await api('/api/admin/sources');
  if (serial !== undefined && serial !== viewSerial) return;
  document.getElementById('mainView').innerHTML = `<div class="set"><h1>Sources</h1>
    <p style="color:var(--muted);margin:8px 0 20px">Tout est éteint au départ. Branche les services que tu utilises déjà. Tu restes responsable de ce que tu télécharges : respecte le droit d'auteur de ton pays.</p>
    ${Object.keys(SOURCES).map(srcCard).join('')}
    <h2>Ordre des sources</h2><p style="color:var(--muted);margin-bottom:10px">Pour chaque titre demandé, @@NOM@@ essaie la première source, puis la suivante si rien ne convient.</p>
    <div class="src" id="srcOrder">${srcOrder()}</div></div>`;
}
function srcCard(id) {
  const d = SOURCES[id], c = srcCfg[id], kept = 'Enregistré, laisse vide pour le garder';
  const field = (n, label, val, type, ph, help) => `<label>${label}<input class="input" name="${n}" type="${type}" value="${esc(val)}" placeholder="${esc(ph)}" autocomplete="${type === 'password' ? 'new-password' : 'off'}" spellcheck="false" />${help ? `<small>${help}</small>` : ''}</label>`;
  return `<form class="src" id="src-${id}" onsubmit="srcSave(event,'${id}')"><header><div><h3>${d.name}</h3><p>${d.what}</p></div>
    <input type="checkbox" class="chk" name="enabled" aria-label="Activer ${d.name}" ${c.enabled ? 'checked' : ''} /></header>
    <div class="fields">${field('url', 'Adresse', c.url, 'text', d.url)}
      ${d.key ? field('key', d.key, '', 'password', c.hasKey ? kept : '', d.keyHelp) : ''}
      ${d.login ? field('user', d.key ? 'Ou nom d\'utilisateur' : 'Nom d\'utilisateur', c.user, 'text', '') + field('password', 'Mot de passe', '', 'password', c.hasPassword ? kept : '') : ''}
      ${d.path ? field('path', 'Dossier d\'arrivée, vu par qBittorrent', srcCfg.torrentPath, 'text', '/downloads/torrents') : ''}</div>
    <div class="acts"><button class="btn btn-primary btn-sm">Enregistrer</button><button type="button" class="btn btn-ghost btn-sm" onclick="srcTest('${id}')">Tester la connexion</button>
      ${c.url ? `<button type="button" class="btn btn-ghost btn-sm" onclick="srcForget('${id}')">Effacer</button>` : ''}</div>
    <div class="say" role="status" hidden></div></form>`;
}
const srcOrder = () => srcCfg.order.filter(t => t !== 'extra' || srcCfg.extra).map((t, i, l) => `<div class="src-order"><span style="color:var(--muted)">${i + 1}</span><b>${TIER_NAMES[t]}</b>
  <button class="btn btn-ghost btn-sm" aria-label="Monter ${TIER_NAMES[t]}" onclick="srcMove('${t}',-1)" ${i ? '' : 'disabled'}>Monter</button><button class="btn btn-ghost btn-sm" aria-label="Descendre ${TIER_NAMES[t]}" onclick="srcMove('${t}',1)" ${i < l.length - 1 ? '' : 'disabled'}>Descendre</button></div>`).join('');
function srcRead(id) {
  const f = document.getElementById('src-' + id), v = n => f.elements[n]?.value ?? undefined;
  return { enabled: f.elements.enabled.checked, url: v('url'), user: v('user'), password: v('password'), key: v('key') };
}
function srcSay(id, text, ok) {
  const e = document.querySelector(`#src-${id} .say`);
  e.hidden = false; e.textContent = text; e.className = 'say ' + (ok === undefined ? '' : ok ? 'ok' : 'ko');
}
async function srcSave(ev, id) {
  ev.preventDefault();
  const path = ev.target.elements.path?.value;
  try {
    const change = srcRead(id), r = await postJson('/api/admin/sources', { service: id, change, torrentPath: path });
    applyFeatures(r.features);
    srcCfg = await api('/api/admin/sources');
    ev.target.outerHTML = srcCard(id);
    srcSay(id, !srcCfg[id].enabled ? 'Enregistré. Cette source est éteinte.' : (id === 'prowlarr' || id === 'qbittorrent') && !r.features.torrents ? `Enregistré. Active aussi ${id === 'prowlarr' ? 'qBittorrent' : 'Prowlarr'} pour utiliser les torrents.` : 'Enregistré et activé.', true);
  } catch (e) { srcSay(id, e.message, false); }
}
async function srcTest(id) {
  srcSay(id, 'Essai en cours...');
  try { const r = await postJson('/api/admin/sources/test', { service: id, change: srcRead(id) }); srcSay(id, r.message, r.ok); }
  catch (e) { srcSay(id, e.message, false); }
}
function srcForget(id) {
  openConfirmModal('Effacer ces réglages ?', `${SOURCES[id].name} sera éteint, et son adresse et ses mots de passe seront effacés d'ici.`, async () => {
    try { applyFeatures((await postJson('/api/admin/sources', { service: id, change: { forget: true } })).features); await renderSources(); showToast('Réglages effacés'); }
    catch (e) { srcSay(id, e.message, false); }
  });
}
async function srcMove(t, by) {
  const o = srcCfg.order.filter(x => x !== 'extra' || srcCfg.extra), i = o.indexOf(t);
  [o[i], o[i + by]] = [o[i + by], o[i]];
  for (const x of srcCfg.order) if (!o.includes(x)) o.push(x);
  try { await postJson('/api/admin/sources', { order: o }); srcCfg.order = o; document.getElementById('srcOrder').innerHTML = srcOrder(); }
  catch (e) { showToast(e.message); }
}
function applyFeatures(f) {
  state.features = f;
  document.documentElement.classList.toggle('no-downloads', !f.downloads);
  document.documentElement.classList.toggle('no-podcasts', !f.podcasts);
}

/* ---------- Clavier, gestes, curseurs ---------- */
function initUi() {
  addEventListener('keydown', e => {
    const typing = /^(input|textarea|select)$/i.test(e.target?.tagName || '');
    if (e.key === 'Escape') {
      const m = document.querySelector('.modal-backdrop.open');
      if (m) m.classList.remove('open');
      else if (document.getElementById('panel').classList.contains('open')) closePanel();
      else closeNowPlaying();
      return;
    }
    if (e.key === 'Enter' && e.target?.matches?.('.card[tabindex]')) return e.target.click();
    if (typing || e.metaKey || e.ctrlKey || e.altKey || document.querySelector('.modal-backdrop.open')) return;
    const act = { n: nextTrack, p: prevTrack, q: () => openPanel('queue'), l: () => openPanel('lyrics'),
      f: () => document.getElementById('npOverlay').classList.contains('open') ? closeNowPlaying() : openNowPlaying(),
      '/': () => { const t = document.getElementById('topSearch'); t.offsetParent ? t.focus() : nav('search'); } }[e.key.toLowerCase()];
    if (act) { e.preventDefault(); act(); }
  });
  const swipe = (el, end) => {
    let x, y;
    el.addEventListener('touchstart', e => { const t = e.touches[0]; [x, y] = e.touches.length === 1 && !e.target.closest('input,#npLyrics') ? [t.clientX, t.clientY] : [null]; }, { passive: true });
    el.addEventListener('touchend', e => { if (x == null) return; const t = e.changedTouches[0]; end(t.clientX - x, t.clientY - y); x = null; }, { passive: true });
  };
  const side = (dx, dy) => Math.abs(dx) > 60 && Math.abs(dx) > 2 * Math.abs(dy) && state.playQueue.length > 1 && ((dx < 0 ? nextTrack : prevTrack)(), true);
  swipe(document.querySelector('.player'), (dx, dy) => { if (!side(dx, dy) && dy < -40) openNowPlaying(); });
  const np = document.getElementById('npOverlay');
  swipe(np, (dx, dy) => { if (!side(dx, dy) && dy > 90 && np.scrollTop <= 0) closeNowPlaying(); });
  for (const id of ['lyricsBody', 'npLyrics']) for (const ev of ['wheel', 'touchmove']) document.getElementById(id).addEventListener(ev, () => { lyr.touched = Date.now(); }, { passive: true });
  const fill = r => r.style.setProperty('--v', ((r.value - r.min) / (r.max - r.min) * 100) + '%');
  document.addEventListener('input', e => { if (e.target.matches?.('input.slider')) fill(e.target); });
  setInterval(() => { if (!document.hidden) document.querySelectorAll('input.slider').forEach(r => { if (r.offsetParent) fill(r); }); }, 500);
  new MutationObserver(() => { markPlaying(); refreshTint(); }).observe(document.getElementById('mainView'), { childList: true });
  addEventListener('resize', () => { if (lyricsVisible()) loadLyrics(); });
}
