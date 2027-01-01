/* Interface : thèmes, accueil, bibliothèque, paroles, gestes. Chargé avant le script principal,
   dont il utilise les fonctions globales (state, api, esc, jsArg, artUrl...). */
const ic = (n, c) => `<svg class="ic ${c || ''}" aria-hidden="true"><use href="#i-${n}"/></svg>`;
const store = {
  get: (k, d) => { try { return JSON.parse(localStorage.getItem('app_' + k)) ?? d; } catch { return d; } },
  set: (k, v) => { try { localStorage.setItem('app_' + k, JSON.stringify(v)); } catch {} },
};

/* ---------- Identité : facettes, vides, attente ---------- */
const FACETS = `<svg class="fac" viewBox="0 0 800 300" preserveAspectRatio="xMidYMid slice" aria-hidden="true"><g stroke-width=".6">
  <path style="fill:var(--f3)" d="M800 300H470l90-130 130 20z"/><path style="fill:color-mix(in srgb,var(--f3) 62%,#07060f)" d="M470 300l90-130-190 40-40 90z"/>
  <path style="fill:var(--f2)" d="M520 0h280v120L690 190 560 170z"/><path style="fill:color-mix(in srgb,var(--f2) 72%,#07060f)" d="M800 120v180L690 190z"/>
  <path style="fill:var(--f1)" d="M400 0h120l40 170-190 40z"/><path style="fill:color-mix(in srgb,var(--f1) 30%,var(--encre))" d="M400 0l-30 210-40 90H250L330 0z" opacity=".55"/></g></svg>`;
const empty = (icon, title, text, action, small) => `<div class="empty ${small ? 'small' : ''}"><div class="empty-art">${FACETS}<span>${ic(icon)}</span></div><h3>${title}</h3>${text ? `<p>${text}</p>` : ''}${action || ''}</div>`;
const many = (n, html) => Array.from({ length: n }, () => html).join('');
const bar = (w, h, s) => `<i style="width:${w};height:${h}px;${s || ''}"></i>`;
const skRows = n => many(n, `<div class="trk"><i class="trk-img"></i><div class="trk-txt">${bar('38%', 13)}${bar('22%', 11, 'margin-top:8px')}</div></div>`);
const skCards = n => `<div class="grid">${many(n, `<div class="card"><i class="card-img"></i>${bar('70%', 13)}${bar('45%', 11, 'margin-top:8px')}</div>`)}</div>`;
const skeleton = kind => `<div class="sk" role="status" aria-label="Chargement">${kind === 'cards' ? skCards(10) : kind === 'hero' ? `<div class="sk-hero"><i class="pl-cover"></i><div style="flex:1">${bar('90px', 13)}${bar('55%', 44, 'margin:14px 0')}${bar('35%', 14)}</div></div>${skRows(6)}` : skRows(8)}</div>`;
const WAIT = '<span class="wait-dots" role="status" aria-label="Chargement"><i></i><i></i><i></i></span>';

/* ---------- Fenêtre de saisie (remplace la boîte du navigateur) ---------- */
function openFormModal(title, text, fields, okLabel, onOk) {
  const box = document.getElementById('formModal');
  box.innerHTML = `<form class="modal modal-sm"><div class="modal-hdr"><h3>${esc(title)}</h3></div><div class="modal-body" style="display:grid;gap:14px">${text ? `<p style="color:var(--muted)">${esc(text)}</p>` : ''}
    ${fields.map(f => `<label class="field">${esc(f.label)}<input class="input" name="${f.name}" type="${f.type || 'text'}" ${f.min ? `minlength="${f.min}"` : ''} autocomplete="${f.type === 'password' ? 'new-password' : 'off'}" required />${f.help ? `<small>${esc(f.help)}</small>` : ''}</label>`).join('')}
    </div><div class="modal-ftr"><button type="button" class="btn btn-ghost">Annuler</button><button class="btn btn-primary">${esc(okLabel)}</button></div></form>`;
  const close = () => { box.classList.remove('open'); box.innerHTML = ''; };
  box.onclick = e => { if (e.target === box) close(); };
  box.querySelector('.btn-ghost').onclick = close;
  box.firstChild.onsubmit = e => { e.preventDefault(); const v = Object.fromEntries(new FormData(e.target)); close(); onOk(v); };
  box.classList.add('open');
  box.querySelector('input')?.focus();
}
function openSheet(title, sub, acts) {
  document.getElementById('trkSheetBody').innerHTML = `<div class="sheet-head"><div class="trk-txt"><div class="trk-t">${esc(title)}</div><div class="trk-s">${esc(sub)}</div></div></div>${acts.map(a => `<button class="sheet-act ${a[3] ? 'danger' : ''}" onclick="closeTrackSheet();${a[2]}"><span class="sheet-ico">${ic(a[0])}</span>${esc(a[1])}</button>`).join('')}`;
  document.getElementById('trkSheet').classList.add('open');
}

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
const playAlbumNow = (artist, name) => {
  const list = state.allLibrarySongs.filter(s => s.album === name && (s.displayAlbumArtist || s.artist) === artist).sort((a, b) => (a.discNumber || 1) - (b.discNumber || 1) || (a.track || 0) - (b.track || 0));
  list.length ? playSongList(list, 0) : openAlbumByName(artist, name);
};
const albumCard = a => `<div class="card" role="button" tabindex="0" onclick="openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})">
  <img class="card-img" src="${artUrl(a.coverArt || a.id)}" loading="lazy" alt="" /><div class="card-title">${esc(a.name)}</div><div class="card-sub">${esc(a.artist)}</div>
  <button class="card-play" onclick="event.stopPropagation();playAlbumNow(${jsArg(a.artist)},${jsArg(a.name)})" aria-label="Lire ${esc(a.name)}">${ic('play', 'f')}</button></div>`;
async function playPlaylistNow(id) {
  try { const p = await api('/api/playlist/' + encodeURIComponent(id)); p.entry?.length ? playSongList(p.entry, 0) : showToast('Cette playlist est vide'); }
  catch { showToast('Cette playlist n\'a pas pu se charger'); }
}
const plCard = p => `<div class="card" role="button" tabindex="0" onclick="openPlaylist(${jsArg(p.id)})">
  <img class="card-img" src="${esc(plCoverUrl(p))}" loading="lazy" alt="" /><div class="card-title">${esc(p.name)}</div><div class="card-sub">${p.sharedBy ? `De ${esc(p.sharedBy)} · ` : ''}${plural(p.songCount || 0, 'titre')}</div>
  ${p.songCount ? `<button class="card-play" onclick="event.stopPropagation();playPlaylistNow(${jsArg(p.id)})" aria-label="Lire ${esc(p.name)}">${ic('play', 'f')}</button>` : ''}</div>`;
const plural = (n, word) => `${n} ${word}${n > 1 ? 's' : ''}`;
function renderHome(banner) {
  const h = new Date().getHours();
  const hello = h < 5 ? 'Bonne nuit' : h < 18 ? 'Bonjour' : 'Bonsoir';
  const tiles = [], seen = new Set();
  const push = (k, html) => { if (!seen.has(k) && tiles.length < 8) { seen.add(k); tiles.push(html); } };
  const tile = (img, name, act) => `<button class="tile" onclick="${act}"><img src="${esc(img)}" alt="" /><span>${esc(name)}</span></button>`;
  for (const c of store.get('recent_' + state.user, [])) {
    if (c.type === 'playlist') { const p = state.playlists.find(x => x.id === c.id); if (p) push(c.k, tile(plCoverUrl(p), p.name, `openPlaylist(${jsArg(p.id)})`)); }
    else push(c.k, tile(c.cover, c.name, `openAlbumByName(${jsArg(c.artist)},${jsArg(c.name)})`));
  }
  for (const p of state.playlists) if (!p.favorites || p.songCount) push('p' + p.id, tile(plCoverUrl(p), p.name, `openPlaylist(${jsArg(p.id)})`));
  for (const a of state.homeAlbums) push('a' + a.artist + a.name, tile(artUrl(a.coverArt || a.id), a.name, `openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})`));
  const songs = state.homeSongs.slice(0, 12);
  setTL('home', songs, 'nd');
  const covers = [...new Set(state.homeAlbums.map(a => artUrl(a.coverArt || a.id)))];
  const turn = new Date().getDate() % Math.max(1, covers.length), fan = covers.slice(turn).concat(covers.slice(0, turn)).slice(0, 3);
  const full = songs.length || state.homeAlbums.length;
  const hero = full
    ? `<button class="hero" onclick="playPersonalMix()">${FACETS}<span><b>Mix pour toi</b><small>Tes écoutes et tes derniers ajouts, mélangés à chaque lancement.</small><em>${ic('play', 'f')} Écouter</em></span>${fan.length === 3 ? `<span class="fan">${fan.map(x => `<img src="${esc(x)}" alt="" />`).join('')}</span>` : ''}</button>`
    : `<button class="hero" onclick="state.importMode='upload';nav('import')">${FACETS}<span><b>Pose ton premier disque</b><small>Envoie des fichiers depuis cet appareil${state.isAdmin ? ', ou copie-les dans le dossier de musique du serveur' : ''}.</small><em>${ic('plus')} Ajouter de la musique</em></span></button>`;
  return `<h1>${hello}${state.user ? ', ' + esc(state.user) : ''}</h1><div id="updateNote">${updateHtml()}</div>${banner}${hero}${recapSeason() && full ? recapButton(recapSeason()) : ''}
    ${tiles.length ? `<div class="tiles">${tiles.join('')}</div>` : ''}
    <h2><span>Tes playlists</span><button class="btn btn-ghost btn-sm" onclick="openPlaylistModal(null)">${ic('plus')} Créer</button></h2>
    ${state.playlists.length ? `<div class="shelf">${state.playlists.map(plCard).join('')}</div>` : empty('queue', 'Aucune playlist pour l\'instant', 'Rassemble des titres, ou reprends une playlist Spotify ou Apple Music.', `<button class="btn btn-ghost btn-sm" onclick="nav('import')">Importer une playlist</button>`, true)}
    ${state.homeAlbums.length ? `<h2><span>Tes albums</span><button class="btn btn-ghost btn-sm" onclick="nav('albums')">Tout voir</button></h2><div class="shelf">${state.homeAlbums.slice(0, 20).map(albumCard).join('')}</div>` : ''}
    <div id="discover">${discoverHtml()}</div>
    ${songs.length ? `<h2><span>Derniers titres ajoutés</span><button class="btn btn-ghost btn-sm" onclick="nav('tracks')">Tout voir</button></h2><div class="trk-list">${songs.map((s, i) => trkRow('home', i)).join('')}</div>` : ''}`;
}
/* ---------- Nouvelle version (administrateurs) ---------- */
let updateAt = 0;
async function loadUpdate() {
  if (!state.isAdmin || Date.now() - updateAt < 60 * 60e3) return;
  updateAt = Date.now();
  try { state.update = await api('/api/update'); } catch { return; }
  showUpdate();
  if (state.update.job?.state === 'encours') followUpdate();
}
function showUpdate() {
  const note = document.getElementById('updateNote'), row = document.getElementById('updateRow');
  if (note) note.innerHTML = updateHtml();
  if (row) row.innerHTML = updateRow();
}
function updateHtml() {
  const u = state.update, job = u?.job, go = act => `<button class="btn btn-primary btn-sm" onclick="${act}">Mettre à jour</button>`;
  if (!state.isAdmin || !u) return '';
  if (job?.state === 'encours') return `<div class="update-note" role="status"><span>Mise à jour en cours &nbsp;${WAIT}<small>Une sauvegarde est faite d'abord. La musique s'arrête une à deux minutes, puis la page revient toute seule.</small></span></div>`;
  const last = job ? `<div class="update-note" role="status"><span>${updateResult(job)}</span>${!u.version && !['reussie', 'refusee'].includes(job.state) ? go('askUpdate()') : ''}</div>` : '';
  if (!u.version) return last;
  return `${last}<div class="update-note"><span>La version ${esc(u.version)} est disponible</span>${go('askUpdate()')}<a class="btn btn-ghost btn-sm" href="${esc(u.url)}" target="_blank" rel="noopener noreferrer">Voir</a><button class="btn btn-ghost btn-sm" onclick="changeUpdate({ hide: ${jsArg(u.version)} })">Masquer</button></div>`;
}
const UPDATE_REASONS = {
  moment: 'Ce n\'est pas le bon moment pour ce serveur. Réessaie plus tard.',
  telechargement: 'La nouvelle version n\'a pas pu être téléchargée. Réessaie plus tard.',
  signature: 'La signature officielle n\'a pas pu être vérifiée. Par prudence, rien n\'est installé.',
  compose: 'Cette fois, le fichier compose.yml ou un réglage doit changer aussi. Utilise les commandes.',
  figee: 'Le réglage ZIKASSO_VERSION bloque la version dans le fichier .env.',
  construite: 'Cette installation est construite depuis les sources. Utilise les commandes.',
  ajour: 'Tu as déjà la dernière version officielle.',
  ancienne: 'La version proposée est plus ancienne que la tienne.',
  arretee: 'Zikasso ne répondait pas normalement avant de commencer.',
  place: 'Il manque de la place sur le disque pour la sauvegarde.',
  coupure: 'Le serveur s\'est arrêté au milieu.',
  sauvegarde: 'La sauvegarde a échoué.',
  demarrage: 'La nouvelle version n\'a pas démarré correctement.',
};
function updateResult(job) {
  const why = UPDATE_REASONS[job.reason] || '', v = esc(job.version);
  if (job.state === 'reussie') return `Mise à jour réussie<small>La version ${v} est en service.</small>`;
  if (job.state === 'remise') return `Ancienne version remise<small>${why} Tes données d'avant la mise à jour sont en place.</small>`;
  if (job.state === 'bloquee') return `Mise à jour bloquée<small>${why}${state.update.install ? ' Regarde le journal avec docker compose logs mise-a-jour' : ''}</small>`;
  return job.reason === 'ajour' ? why : `Rien n'a été changé<small>${why}</small>`;
}
function askUpdate() {
  const u = state.update;
  if (u.helper && !(u.job?.state === 'refusee' && ['compose', 'figee', 'construite'].includes(u.job.reason)))
    return openFormModal('Mettre à jour @@NOM@@', 'Une sauvegarde est faite, puis la dernière version officielle est installée. La musique s\'arrête une à deux minutes pour tout le monde. Si quelque chose rate, l\'ancienne version est remise.', [], 'Mettre à jour', startUpdate);
  const lines = u.install === 'source' ? ['git pull', 'docker compose up -d --build'] : u.install === 'image' ? ['git pull', 'docker compose pull', 'docker compose up -d'] : null;
  const box = document.getElementById('formModal');
  const close = () => { box.classList.remove('open'); box.innerHTML = ''; };
  box.innerHTML = `<div class="modal modal-sm" role="dialog" aria-modal="true" aria-label="Mettre à jour"><div class="modal-hdr"><h3>Mettre à jour @@NOM@@</h3></div><div class="modal-body update-how">
    ${lines ? `<p>Fais d'abord une sauvegarde. Puis, sur la machine, dans le dossier de @@NOM@@ :</p><textarea class="input" readonly rows="${lines.length}" aria-label="Commandes" onclick="this.select()">${lines.join('\n')}</textarea>
    <p><small>Avec Portainer, Unraid ou un outil du même genre, utilise plutôt son propre bouton de mise à jour.</small></p>${u.install === 'image' ? `<p><small>Pour tout faire d'un clic la prochaine fois, active le programme de mise à jour : c'est expliqué dans le README.</small></p>` : ''}`
    : `<p>Cette installation n'utilise pas l'image Docker : remplace le programme comme tu l'as installé, après une sauvegarde.</p>`}
    </div><div class="modal-ftr"><button type="button" class="btn btn-ghost">Fermer</button>${lines ? '<button type="button" class="btn btn-primary">Copier</button>' : ''}</div></div>`;
  box.onclick = e => { if (e.target === box) close(); };
  box.querySelector('.btn-ghost').onclick = close;
  const copy = box.querySelector('.btn-primary');
  if (copy) copy.onclick = async () => { try { await navigator.clipboard.writeText(lines.join('\n')); showToast('Commandes copiées'); } catch { box.querySelector('textarea').select(); showToast('Copie les lignes sélectionnées'); } };
  box.classList.add('open');
}
async function startUpdate() {
  try { state.update = await postJson('/api/update/start', {}); } catch (e) { return showToast(e.status ? e.message : 'Impossible pour le moment.'); }
  showUpdate(); followUpdate();
}
// Pendant la coupure, les demandes échouent : on attend le retour du serveur.
let following = false;
async function followUpdate() {
  if (following) return;
  following = true;
  const before = state.update.running;
  while (state.update.job?.state === 'encours') {
    await new Promise(r => setTimeout(r, 3000));
    try { state.update = await api('/api/update'); } catch { }
  }
  following = false;
  if (state.update.running !== before) location.reload(); else showUpdate();
}
function updateRow() {
  const u = state.update;
  if (!u) return '';
  const what = u.allowed ? 'Une fois par jour, le serveur demande à GitHub la dernière version. GitHub voit l\'adresse de ton serveur, pas son numéro de version. Rien ne s\'installe sans ton clic.' : 'Indisponible sur un serveur de secours ou sans recherches Internet.';
  return `<div class="set-row"><div>Signaler les nouvelles versions<small>${what}</small></div>${u.allowed ? `<input type="checkbox" class="sw" aria-label="Signaler les nouvelles versions" ${u.on ? 'checked' : ''} onchange="changeUpdate({ on: this.checked })" />` : ''}</div>${u.allowed && u.on && u.job?.state !== 'encours' ? `<div class="set-row"><div>Nouvelle version<small>Ta version : ${esc(u.running)}</small></div><button class="btn btn-ghost btn-sm" onclick="checkUpdate(this)">Vérifier maintenant</button></div>` : ''}${updateHtml()}`;
}
async function checkUpdate(btn) {
  btn.disabled = true;
  try { state.update = await postJson('/api/update', { check: true }); if (!state.update.version) showToast('Aucune nouvelle version trouvée'); } catch (e) { showToast(e.status ? e.message : 'Impossible pour le moment.'); }
  showUpdate();
}
async function changeUpdate(change) {
  try { state.update = await postJson('/api/update', change); } catch { showToast('Impossible pour le moment.'); }
  showUpdate();
}

/* ---------- À découvrir ---------- */
const WHY = { listened: a => `Parce que tu écoutes ${a}`, favorite: a => `Parce que ${a} est dans tes favoris`, playlist: a => `Parce que ${a} est dans tes playlists` };
let discoverAt = 0;
/* Demandé après l'accueil : une source lente ou en panne ne le retarde jamais. */
async function loadDiscover(force) {
  if (!force && Date.now() - discoverAt < 5 * 60e3) return;
  discoverAt = Date.now();
  try { state.discover = await api('/api/discover'); } catch { discoverAt = 0; return; }
  showDiscover();
}
function showDiscover() {
  const box = document.getElementById('discover');
  if (box) box.innerHTML = discoverHtml();
}
function discoverHtml() {
  const d = state.discover;
  if (!d || !d.enabled || d.empty) return '';
  const rows = d.tracks.map((t, i) => {
    const art = t.cover ? `<img src="/api/discover/${t.id}/cover" loading="lazy" alt="" />` : `<img src="/logo.png" alt="" />`;
    const play = t.preview ? `<button class="disc-art" data-preview="${t.id}" onclick="togglePreview(${t.id})" aria-label="Écouter un extrait de ${esc(t.title)}">${art}<span>${ic(preview.id === t.id ? 'pause' : 'play', 'f')}</span></button>` : `<span class="disc-art">${art}</span>`;
    return `<div class="disc">${play}
      <div class="disc-txt"><b>${esc(t.title)}</b><small>${esc(t.artist)}</small><em>${esc((WHY[t.why] || WHY.listened)(t.because))}</em></div>
      <div class="disc-act">${state.features.downloads ? `<button class="icon-mini" onclick="askDiscover(${i},this)" title="Télécharger" aria-label="Télécharger ${esc(t.title)}">${ic('down')}</button>` : ''}
        <button class="icon-mini" onclick="dismissDiscover(${i})" title="Pas intéressé" aria-label="Pas intéressé par ${esc(t.artist)}">${ic('x')}</button></div></div>`;
  }).join('');
  const albums = d.albums.map(a => `<div class="card" role="button" tabindex="0" onclick="openAlbum(${jsArg(a.id)})"><img class="card-img" src="${esc(a.cover)}" loading="lazy" alt="" /><div class="card-title">${esc(a.title)}</div><div class="card-sub">${esc(a.artist)}</div></div>`).join('');
  const hint = !d.personal ? `<p class="disc-note">Écoute quelques titres ou mets des favoris : des artistes nouveaux te seront proposés ici.</p>` : '';
  const back = d.hidden ? `<p class="disc-note"><button class="btn btn-ghost btn-sm" onclick="restoreDiscover()">Revoir les artistes écartés (${d.hidden})</button></p>` : '';
  if (!rows && !albums && !hint && !back) return '';
  return `<h2>À découvrir</h2>${hint}${rows ? `<div class="disc-list">${rows}</div>` : ''}
    ${albums ? `<h3 class="disc-sub">${esc(`D'autres albums de ${d.albumsOf}`)}</h3><div class="shelf">${albums}</div>` : ''}${back}`;
}
/* Extraits de 30 secondes : un lecteur à part, qui ne touche pas à la file d'écoute. */
const preview = { id: 0, audio: null };
function stopPreview() {
  preview.id = 0;
  preview.audio?.pause();
  showDiscover();
}
function togglePreview(id) {
  if (preview.id === id) return stopPreview();
  if (!preview.audio) {
    preview.audio = new Audio();
    preview.audio.addEventListener('ended', stopPreview);
    for (const el of [audioA, audioB]) el.addEventListener('play', () => { if (preview.id) stopPreview(); });
  }
  if (!audio.paused) audio.pause();
  preview.id = id;
  preview.audio.src = `/api/discover/${id}/preview`;
  preview.audio.volume = state.masterVol;
  preview.audio.play().catch(() => { if (preview.id === id) { stopPreview(); showToast('Extrait indisponible pour le moment.'); } });
  showDiscover();
}
async function askDiscover(i, btn) {
  const t = state.discover.tracks[i];
  btn.disabled = true;
  try { await queueTrackObj(t.artist, t.title, null); } catch { btn.disabled = false; showToast('Erreur lors du lancement du téléchargement'); }
}
async function dismissDiscover(i) {
  const t = state.discover.tracks[i], same = x => x.artist.toLowerCase() === t.artist.toLowerCase();
  if (preview.id === t.id) stopPreview();
  try { await api('/api/discover/dismiss', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ artist: t.artist }) }); }
  catch { showToast('Impossible pour le moment.'); return; }
  state.discover.tracks = state.discover.tracks.filter(x => !same(x));
  state.discover.hidden++;
  showDiscover();
  showToast(`${t.artist} ne te sera plus proposé`);
}
async function restoreDiscover() {
  try { await api('/api/discover/dismiss', { method: 'DELETE' }); } catch { showToast('Impossible pour le moment.'); return; }
  await loadDiscover(true);
}

/* L'accueil s'affiche tout de suite, puis se met à jour si la bibliothèque a changé. */
async function freshHome(serial) {
  const sign = () => JSON.stringify([state.playlists, state.homeAlbums.length, state.homeSongs.map(s => s.id)]);
  const before = sign();
  await refreshPlaylists();
  if (serial === viewSerial && sign() !== before) document.getElementById('mainView').innerHTML = renderHome('');
}

/* ---------- Recherche : page de départ ---------- */
const recentSearches = () => store.get('searches_' + state.user, []);
function rememberSearch(q) {
  q = q.trim(); if (q.length < 3) return;
  store.set('searches_' + state.user, [q, ...recentSearches().filter(x => x.toLowerCase() !== q.toLowerCase() && !q.toLowerCase().startsWith(x.toLowerCase()))].slice(0, 8));
}
const GENRE_LOOKS = ['--g:var(--f1)', '--g:var(--f2)', '--g:var(--f3)', '--g:color-mix(in srgb,var(--f2) 50%,var(--encre));--gt:#fff', '--g:color-mix(in srgb,var(--f3) 42%,var(--encre));--gt:#fff', '--g:color-mix(in srgb,var(--f1) 62%,var(--f2))'];
function renderSearchStart() {
  const box = document.getElementById('catRes');
  if (!box || state.lastSearchQuery.trim()) return;
  const m = new Map();
  for (const s of state.allLibrarySongs) if (s.genre) { if (!m.has(s.genre)) m.set(s.genre, { n: 0, cover: artUrl(s.id) }); m.get(s.genre).n++; }
  const genres = [...m].sort((a, b) => b[1].n - a[1].n).slice(0, 12), past = recentSearches();
  const albums = [...state.homeAlbums].sort((a, b) => (a.id + new Date().getHours()).localeCompare(b.id) || 0).slice(0, 12);
  box.innerHTML = `${past.length ? `<h2><span>Dernières recherches</span><button class="btn btn-ghost btn-sm" onclick="store.set('searches_'+state.user,[]);renderSearchStart()">Effacer</button></h2><div class="chips">${past.map(q => `<button class="chip" onclick="searchFor(${jsArg(q)})">${esc(q)}</button>`).join('')}</div>` : ''}
    ${genres.length ? `<h2>Tes genres</h2><div class="genres">${genres.map(([g, d], i) => `<button class="genre" style="${GENRE_LOOKS[i % GENRE_LOOKS.length]}" onclick="openGenre(${jsArg(g)})"><b>${esc(g)}</b><small>${plural(d.n, 'titre')}</small><img src="${esc(d.cover)}" alt="" loading="lazy" /></button>`).join('')}</div>` : ''}
    ${albums.length ? `<h2>À réécouter</h2><div class="shelf">${albums.map(albumCard).join('')}</div>` : ''}
    ${!genres.length && !albums.length ? empty('search', 'Cherche un artiste, un album ou un titre', 'Les titres déjà dans ta bibliothèque se lisent tout de suite.') : ''}`;
}
function openGenre(g) { state.tracksFilter = g; nav('tracks'); }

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
  if (lib.kind === 'playlists') out = state.playlists.filter(p => ok(p.name)).map(p => row(`openPlaylist(${jsArg(p.id)})`, plCoverUrl(p), p.name, `${p.sharedBy ? 'De ' + p.sharedBy : p.sharedWith ? 'Partagée' : 'Playlist'} · ${plural(p.songCount || 0, 'titre')}`, state.view === 'playlist' && state.currentPlaylistObj?.id === p.id ? 'active' : '')).join('');
  else if (lib.kind === 'albums') out = state.homeAlbums.filter(a => ok(a.name + ' ' + a.artist)).map(a => row(`openAlbumByName(${jsArg(a.artist)},${jsArg(a.name)})`, artUrl(a.coverArt || a.id), a.name, a.artist)).join('');
  else out = libraryArtists().filter(a => ok(a.name)).map(a => row(`openLocalArtist(${jsArg(a.name)})`, a.cover, a.name, `Artiste · ${a.n} titre${a.n > 1 ? 's' : ''}`, 'round')).join('');
  return out || `<p style="color:var(--muted);padding:14px 10px;font-size:.92rem">${lib.q ? 'Aucun résultat.' : "Rien ici pour l'instant."}</p>`;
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
  show(`<p class="ly-empty">${WAIT}</p>`);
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

/* ---------- Favoris ---------- */
const favLabel = on => on ? 'Retirer des favoris' : 'Ajouter aux favoris';
const favBtn = id => { const on = state.favs.has(id); return `<button class="fav ${on ? 'on' : ''}" data-fav="${esc(id)}" onclick="event.stopPropagation();toggleFav(this.dataset.fav)" title="${favLabel(on)}" aria-label="${favLabel(on)}" aria-pressed="${on}">${ic('heart', on ? 'f' : '')}</button>`; };
const songFav = q => state.authenticated && q?.id && q.type !== 'podcast' ? favBtn(q.id) : '';
function markFavs() {
  document.querySelectorAll('[data-fav]').forEach(b => { b.outerHTML = favBtn(b.dataset.fav); });
  const cur = state.playQueue[state.playIdx];
  for (const id of ['pFav', 'npFav']) document.getElementById(id).innerHTML = songFav(cur);
}
async function toggleFav(id) {
  const on = !state.favs.has(id), apply = v => { v ? state.favs.add(id) : state.favs.delete(id); markFavs(); };
  apply(on);
  try { await api('/api/favorites', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ id, on }) }); }
  catch { apply(!on); showToast('Le favori n\'a pas pu être enregistré'); return; }
  showToast(on ? 'Ajouté aux favoris' : 'Retiré des favoris');
  const p = state.playlists.find(x => x.favorites);
  if (p) { p.songCount = state.favs.size; refreshLibrary(); }
  if (state.view === 'playlist' && state.currentPlaylistObj?.favorites) openPlaylist(state.currentPlaylistObj.id, true);
}
/* ---------- Ton année : visible par la seule personne connectée ---------- */
// Secondes réellement entendues du titre en cours, envoyées quand il se termine ou change.
const ear = { item: null, sec: 0, at: 0 };
function hear(t) { const d = t - ear.at; ear.at = t; if (ear.item && d > 0 && d < 2) ear.sec += d; }
function flushHeard(next) {
  const { item, sec } = ear;
  Object.assign(ear, { item: next || null, sec: 0, at: 0 });
  if (!item?.id || item.type === 'podcast' || item.offline || sec < 1 || !state.authenticated) return;
  fetch('/api/heard', { method: 'POST', keepalive: true, headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id: item.id, title: item.title || '', artist: item.artist || '', duration: Math.round(item.duration || 0), seconds: Math.round(sec), offset: -new Date().getTimezoneOffset() }) }).catch(() => {});
}
addEventListener('pagehide', () => flushHeard(ear.item));
const recapSeason = () => { const d = new Date(), m = d.getMonth(); return m === 11 ? d.getFullYear() : m === 0 ? d.getFullYear() - 1 : 0; };
const listenTime = s => s < 7200 ? plural(Math.round(s / 60), 'minute') : plural(Math.round(s / 3600), 'heure');
const recapButton = year => `<button class="recap-link" onclick="openRecap(${year})">${FACETS}<b>Ton année ${year}</b><small>Tes artistes, tes titres et tes heures d'écoute.</small></button>`;
async function openRecap(year, skipPush) {
  state.view = 'recap';
  const serial = pushRoute('annee/' + year, { view: 'recap', id: year }, skipPush);
  const d = await loadPage(serial, '', '/api/recap?year=' + encodeURIComponent(year));
  if (!d) return;
  const el = document.getElementById('mainView'), num = n => n.toLocaleString('fr-FR');
  const pick = d.years.length > 1 ? `<div class="chips">${d.years.map(y => `<button class="chip ${y === d.year ? 'on' : ''}" onclick="openRecap(${jsArg(y)})">${esc(y)}</button>`).join('')}</div>` : '';
  if (d.plays < 5) { el.innerHTML = `<h1>Ton année ${esc(d.year)}</h1>${pick}${empty('disc', 'Ton année commence', 'Écoute quelques titres : tes artistes, tes heures et tes mois préférés apparaîtront ici.', '<button class="btn btn-primary" onclick="playPersonalMix()">Lancer un mix</button>')}`; return; }
  state.recapSongs = d.songs;
  const t = d.tracks[0], a = d.artists[0], big = Math.max(...d.months), best = d.months.indexOf(big), hour = d.hours.indexOf(Math.max(...d.hours));
  const name = (i, style) => new Date(2024, i, 1).toLocaleDateString('fr-FR', { month: style });
  const mood = hour < 6 ? 'Plutôt de la nuit' : hour < 12 ? 'Plutôt du matin' : hour < 18 ? 'Plutôt de l\'après-midi' : 'Plutôt du soir';
  const rank = (i, img, x, y, n) => `<li><span class="rank">${i + 1}</span><img src="${artUrl(img)}" alt="" loading="lazy" /><div><b>${esc(x)}</b>${y ? `<small>${esc(y)}</small>` : ''}</div><span class="n">${n}</span></li>`;
  el.innerHTML = `<div class="head"><h1>Ton année ${esc(d.year)}</h1>${d.songs.length ? `<div><button class="btn btn-primary" onclick="playSongList(state.recapSongs, 0)">${ic('play', 'f')} Écouter ton année</button></div>` : ''}</div>${pick}
    <div class="recap">
      <section class="rc rc-time">${FACETS}<strong>${num(d.seconds < 7200 ? Math.round(d.seconds / 60) : Math.round(d.seconds / 3600))}</strong><b>${d.seconds < 7200 ? 'minutes' : 'heures'} de musique</b><p>${plural(d.days, 'jour')} avec du son, ${plural(d.track_count, 'titre')} et ${plural(d.artist_count, 'artiste')}.</p></section>
      <section class="rc rc-artist"><img src="${artUrl(a.cover)}" alt="" /><div><small>Ton artiste</small><h2>${esc(a.name)}</h2><p>${listenTime(a.seconds)} en sa compagnie</p></div></section>
      <section class="rc rc-song"><img src="${artUrl(t.id)}" alt="" /><div><small>Ton titre</small><h2>${esc(t.title)}</h2><p>${esc(t.artist)} · ${plural(t.plays, 'écoute')}</p></div></section>
      <section class="rc rc-hour"><small>Ton heure</small><h2>${hour} h</h2><p>${mood}</p></section>
      <section class="rc rc-list"><h3>Tes titres</h3><ol>${d.tracks.map((x, i) => rank(i, x.id, x.title, x.artist, plural(x.plays, 'écoute'))).join('')}</ol></section>
      <section class="rc rc-list"><h3>Tes artistes</h3><ol>${d.artists.map((x, i) => rank(i, x.cover, x.name, '', listenTime(x.seconds))).join('')}</ol></section>
      <section class="rc rc-months"><h3>Mois par mois</h3><p>Le plus musical : ${name(best, 'long')} (${listenTime(big)}).</p>
        <ul class="bars">${d.months.map((s, i) => `<li tabindex="0" class="${i === best ? 'best' : ''}" aria-label="${name(i, 'long')} : ${listenTime(s)}"><span class="tip">${listenTime(s)}</span><i style="height:${s ? Math.max(3, s / big * 100) : 0}%"></i><em>${name(i, 'narrow')}</em></li>`).join('')}</ul></section>
      ${d.genres.length ? `<section class="rc rc-genres"><h3>Tes genres</h3>${d.genres.map((g, i) => `<b style="font-size:${[2.5, 1.9, 1.5, 1.2][i]}rem">${esc(g.name)}</b>`).join('')}</section>` : ''}
    </div><p class="quiet" style="margin-top:16px">Cette page n'est visible que par toi. Seul le temps vraiment écouté compte.</p>`;
}

/* ---------- Radio : la file se remplit toute seule, à partir de la bibliothèque ---------- */
async function startRadio(song) {
  if (!song?.id || song.type === 'podcast') return;
  let songs;
  try { songs = (await postJson('/api/radio', { id: song.id })).songs; }
  catch { return showToast('La radio n\'a pas pu démarrer'); }
  if (!songs.length) return showToast('Il faut d\'autres titres dans ta bibliothèque pour lancer une radio');
  const cur = state.playQueue[state.playIdx];
  // Le titre de départ est déjà en lecture : il continue, seule la suite change.
  if (cur?.id === song.id && !cur.offline) { state.playQueue = [cur, ...songs.map(queueItem)]; state.playIdx = 0; state.radio = { id: song.id, title: song.title }; onTrackChanged(); updatePlayQueuePill(); }
  else { state.playQueue = [queueItem(song), ...songs.map(queueItem)]; state.radio = { id: song.id, title: song.title }; playAt(0); }
  showToast(`Radio lancée d'après «\u00a0${song.title}\u00a0»`);
}
let radioBusy = false;
async function feedRadio() {
  const r = state.radio;
  if (!r || radioBusy || state.playQueue.length - state.playIdx > 6) return;
  radioBusy = true;
  try {
    const { songs } = await postJson('/api/radio', { id: r.id, exclude: state.playQueue.slice(-2000).map(q => q.id) });
    if (state.radio === r) { state.playQueue.push(...songs.map(queueItem)); updatePlayQueuePill(); if (document.getElementById('panel').dataset.tab === 'queue') renderPlayQueueBody(); }
  } catch {}
  radioBusy = false;
}
function stopRadio() { state.radio = null; renderPlayQueueBody(); showToast('Radio arrêtée : la file ne se remplit plus'); }

function onTrackChanged() {
  feedRadio();
  const playing = state.playQueue[state.playIdx];
  document.getElementById('npRadio').hidden = !playing || playing.type === 'podcast' || !!playing.offline;
  markFavs();
  markPlaying(); refreshTint();
  if (lyricsVisible()) loadLyrics();
  const p = document.getElementById('panel');
  if (p.classList.contains('open') && p.dataset.tab === 'queue') renderPlayQueueBody();
}

/* ---------- Partage : personnes du serveur et liens ---------- */
const plEditable = p => !!p && !p.favorites && p.canEdit !== false;
const longDate = secs => new Date(secs * 1000).toLocaleDateString('fr-FR', { day: 'numeric', month: 'long', year: 'numeric' });
const linkUrl = token => `${location.origin}/p/${token}`;
function playlistRefused(e, id) {
  if (e.status === 409) { showToast('Quelqu\'un vient de modifier cette playlist : elle a été rechargée'); if (id) openPlaylist(id, true); }
  else showToast(e.status === 403 ? 'Tu peux écouter cette playlist, pas la modifier' : 'La playlist n\'a pas pu être modifiée');
}
function askLeavePlaylist() {
  const pl = state.currentPlaylistObj;
  openConfirmModal('Quitter la playlist', `« ${pl.name} » disparaîtra de ton profil. ${pl.sharedBy} pourra la partager à nouveau avec toi.`, async () => {
    try { await api(`/api/playlists/${encodeURIComponent(pl.id)}/delete`, { method: 'POST' }); } catch (e) { return playlistRefused(e); }
    await refreshPlaylists(); nav('home');
  }, 'Quitter');
}
async function copyLink(token) {
  const url = linkUrl(token);
  if (navigator.share && matchMedia('(pointer: coarse)').matches) { try { await navigator.share({ url }); return; } catch (e) { if (e.name === 'AbortError') return; } }
  try { await navigator.clipboard.writeText(url); showToast('Lien copié'); }
  catch { const f = document.querySelector(`[data-url="${token}"]`); if (f) { f.focus(); f.select(); showToast('Copie le lien sélectionné'); } }
}
const linkRow = (l, named) => `<div class="link-row"><div class="link-top"><div>${named ? `<b>${esc(l.title)}</b>` : ''}<small>Jusqu'au ${longDate(l.expires)}${l.guest ? ' · sans compte' : ''}</small></div>
  <button class="act" title="Copier" aria-label="Copier le lien" onclick="copyLink('${l.token}')">${ic('link')}</button><button class="act danger" title="Fermer ce lien" aria-label="Fermer ce lien" onclick="closeLink('${l.token}',this)">${ic('trash')}</button></div>
  <input class="input" readonly data-url="${l.token}" value="${esc(linkUrl(l.token))}" aria-label="Adresse du lien" onclick="this.select()" /></div>`;
async function closeLink(token, btn) {
  btn.disabled = true;
  try { await api('/api/links/' + token, { method: 'DELETE' }); } catch (e) { if (e.status !== 404) { btn.disabled = false; return showToast(e.message); } }
  const row = btn.closest('.link-row'), box = row.parentElement; row.remove();
  if (!box.children.length) box.innerHTML = '<small class="quiet">Aucun lien ouvert.</small>';
  showToast('Lien fermé : il ne marche plus');
}
function shareBox(title, body) {
  const box = document.getElementById('formModal');
  box.innerHTML = `<div class="modal modal-sm" role="dialog" aria-modal="true" aria-label="${esc(title)}"><div class="modal-hdr"><h3>${esc(title)}</h3><button class="act" aria-label="Fermer" onclick="closeShare()">${ic('x')}</button></div><div class="modal-body share">${body}</div></div>`;
  box.onclick = e => { if (e.target === box) closeShare(); };
  box.classList.add('open');
}
function closeShare() { const b = document.getElementById('formModal'); b.classList.remove('open'); b.innerHTML = ''; }
let shareTarget = null;
const shareAlbum = () => openShare({ kind: 'album', title: state.albumHead.title, artist: state.albumHead.artist || '', songs: state.albumTracks.filter(t => t.localId).map(t => t.localId) }, state.albumHead.title);
async function openShare(target, name) {
  shareTarget = target;
  const own = target.kind === 'playlist';
  shareBox(`Partager « ${name} »`, `${own ? `<h4>Avec les comptes de ce serveur</h4><div id="sharePeople">${WAIT}</div>` : ''}
    <h4>Avec un lien</h4><p class="quiet">Une personne qui a un compte ici l'ouvre et l'ajoute à son profil.</p>
    <label class="field">Durée<select class="input" id="shareDays"><option value="1">1 jour</option><option value="7" selected>7 jours</option><option value="30">30 jours</option><option value="90">3 mois</option><option value="365">1 an</option></select></label>
    ${state.features.guests ? `<div class="set-row"><div>Écoute sans compte<small>Toute personne qui a le lien peut écouter ces titres, et rien d'autre.</small></div><input type="checkbox" class="sw" id="shareGuest" aria-label="Écoute sans compte" /></div>` : ''}
    <button class="btn btn-primary" onclick="createLink(this)">${ic('link')} Créer le lien</button><div id="shareLinks"></div>`);
  if (own) loadPeople(target.id);
  loadLinks();
}
async function loadLinks() {
  const box = document.getElementById('shareLinks'), t = shareTarget;
  try {
    const { links } = await api('/api/links');
    if (box?.isConnected) box.innerHTML = links.filter(l => t.kind === 'playlist' ? l.playlist === t.id : l.kind === 'album' && l.title === t.title).map(l => linkRow(l)).join('');
  } catch {}
}
async function loadPeople(id) {
  const box = document.getElementById('sharePeople');
  let people;
  try { people = (await api(`/api/playlists/${encodeURIComponent(id)}/share`)).people; } catch (e) { box.textContent = e.message; return; }
  box.innerHTML = people.length ? people.map(p => `<div class="line"><span class="avatar">${esc(p.name[0].toUpperCase())}</span><div><b>${esc(p.name)}</b></div>
    <select class="input" aria-label="Droit de ${esc(p.name)}" data-was="${p.access}" onchange="setAccess(this,${jsArg(id)},${jsArg(p.name)})">${[['none', 'Pas d\'accès'], ['read', 'Écoute'], ['write', 'Modification']].map(([v, t]) => `<option value="${v}" ${v === p.access ? 'selected' : ''}>${t}</option>`).join('')}</select></div>`).join('')
    : '<p class="quiet">Tu es la seule personne à avoir un compte ici.</p>';
}
async function setAccess(sel, id, user) {
  sel.disabled = true;
  try { await postJson(`/api/playlists/${encodeURIComponent(id)}/share`, { user, access: sel.value }); sel.dataset.was = sel.value; showToast(sel.value === 'none' ? `${user} n'a plus accès` : `Partagée avec ${user}`); refreshPlaylists(); }
  catch (e) { sel.value = sel.dataset.was; showToast(e.message); }
  sel.disabled = false;
}
async function createLink(btn) {
  btn.disabled = true;
  try {
    const l = await postJson('/api/links', { ...shareTarget, days: +document.getElementById('shareDays').value, guest: !!document.getElementById('shareGuest')?.checked });
    await loadLinks(); await copyLink(l.token);
  } catch (e) { showToast(e.message); }
  btn.disabled = false;
}
async function openMyLinks() {
  shareBox('Liens de partage', `<div id="myLinks">${WAIT}</div>`);
  const box = document.getElementById('myLinks');
  try { const { links } = await api('/api/links'); box.innerHTML = links.map(l => linkRow(l, true)).join('') || '<small class="quiet">Aucun lien ouvert.</small>'; }
  catch (e) { box.textContent = e.message; }
}
async function setGuests(sw) {
  sw.disabled = true;
  try { await postJson('/api/admin/guests', { on: sw.checked }); state.features.guests = sw.checked; showToast(sw.checked ? 'Écoute sans compte autorisée' : 'Écoute sans compte éteinte'); }
  catch (e) { sw.checked = !sw.checked; showToast(e.message); }
  sw.disabled = false;
}
async function openShared(token, skipPush) {
  state.view = 'shared';
  const serial = pushRoute('partage/' + token, { view: 'shared', id: token }, skipPush);
  const el = document.getElementById('mainView');
  el.innerHTML = skeleton('hero');
  let d;
  try { d = await api('/api/shared/' + encodeURIComponent(token)); }
  catch (e) {
    if (serial !== viewSerial) return;
    if (e.status !== 404) return pageError();
    el.innerHTML = empty('link', 'Ce lien ne marche plus', 'Il a expiré, ou la personne qui l\'a créé l\'a fermé.', '<button class="btn btn-primary" onclick="nav(\'home\')">Retour à l\'accueil</button>'); return;
  }
  if (serial !== viewSerial) return;
  state.sharedSongs = d.songs;
  setTL('shr', d.songs, 'nd');
  el.innerHTML = `<div class="pl-hero"><img class="pl-cover" src="${d.songs[0] ? artUrl(d.songs[0].id) : '/logo.png'}" alt="" /><div class="pl-meta">
      <div class="pl-badge">${d.kind === 'album' ? 'Album partagé' : 'Playlist partagée'} · ${plural(d.songs.length, 'titre')}</div><div class="pl-title">${esc(d.title)}</div>
      <div class="pl-desc">${d.artist ? esc(d.artist) + ' · ' : ''}${d.mine ? 'Ton lien' : `Partagé par ${esc(d.by)}`}, ouvert jusqu'au ${longDate(d.expires)}</div>
      <div class="pl-actions">${d.songs.length ? `<button class="btn btn-primary" onclick="playSongList(state.sharedSongs, 0)">${ic('play', 'f')} Lire</button>` : ''}${d.songs.length && !d.mine ? `<button class="btn btn-ghost" onclick="keepShared(${jsArg(token)},this)">${ic('plus')} Ajouter à mon profil</button>` : ''}</div></div></div>
    ${d.songs.length ? `<div class="trk-head"><span style="width:26px;text-align:center">#</span><span style="flex:1">Titre</span><span>Durée</span></div><div class="trk-list">${d.songs.map((s, i) => trkRow('shr', i, { num: i + 1 })).join('')}</div>` : empty('music', 'Rien à écouter ici', 'Les titres de ce lien ne sont plus dans la bibliothèque.')}`;
}
async function keepShared(token, btn) {
  btn.disabled = true;
  try { const p = await postJson(`/api/shared/${encodeURIComponent(token)}/keep`, {}); await refreshPlaylists(); showToast(`« ${p.name} » est dans tes playlists`); openPlaylist(p.id); }
  catch (e) { btn.disabled = false; showToast(e.message); }
}

/* ---------- Réglages ---------- */
let installPrompt = null;
addEventListener('beforeinstallprompt', e => { e.preventDefault(); installPrompt = e; if (state.view === 'settings') renderSettings(); });
async function installApp() { if (!installPrompt) return; installPrompt.prompt(); await installPrompt.userChoice; installPrompt = null; renderSettings(); }
async function setLanguage(lang) {
  try { await postJson('/api/language', { lang }); location.reload(); } catch (e) { showToast(e.message); }
}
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
    <div style="height:14px"></div>${row('Couleurs de la pochette', 'Teinte les pages et le lecteur selon l\'album.', `<input type="checkbox" class="sw" aria-label="Couleurs de la pochette" ${look.tint ? 'checked' : ''} onchange="setLook('tint',this.checked)" />`)}
    <h2>Application</h2>${row('Installer @@NOM@@', how, installPrompt ? `<button class="btn btn-primary btn-sm" onclick="installApp()">Installer</button>` : '')}
    ${go('Musique hors ligne', 'Écoute sans réseau sur cet appareil.', "nav('offline')")}
    ${state.isAdmin ? `<div id="updateRow">${updateRow()}</div>` : ''}
    <h2>Écoute</h2>${go('Égaliseur', 'Profils sonores et volume homogène.', 'openEqModal()')}${go('Fondu enchaîné', 'Transition entre les titres.', 'openFadeModal()')}${go('Minuteur', 'Arrêt automatique de la lecture.', 'openSleepModal()')}${go('Appareils', 'Continuer sur un autre appareil.', 'openDevicesModal()')}
    <h2>Compte</h2>${row('Session', esc(state.user), '<button class="btn btn-ghost btn-sm" onclick="logout()">Se déconnecter</button>')}${state.account === 'local' ? `${row('Mot de passe', '8 caractères au minimum.', '<button class="btn btn-ghost btn-sm" onclick="askPassword()">Changer</button>')}` : ''}${row('Langue', 'Pour ton compte, sur tous tes appareils.', `<select class="input lang" aria-label="Langue" onchange="setLanguage(this.value)">${[['auto', 'Automatique'], ['fr', 'Français'], ['en', 'English']].map(([v, t]) => `<option value="${v}" ${v === (state.language || 'auto') ? 'selected' : ''}>${t}</option>`).join('')}</select>`)}${go('Profil et statistiques', esc(state.user), "nav('profile')")}${go('Liens de partage', 'Ceux que tu as créés, avec leur date de fin.', 'openMyLinks()')}${go('Importer', 'Playlist Spotify, Apple Music, texte ou fichiers.', "nav('import')")}${state.isAdmin ? go('Sources', 'Soulseek, torrents et podcasts.', "nav('sources')") + go('Administration', 'Comptes, bibliothèque et état des services.', "nav('admin')") : ''}
    <div class="hide-sm"><h2>Raccourcis clavier</h2>${[['Lecture / pause', 'Espace'], ['Titre suivant, précédent', 'N, P'], ['Avancer, reculer de 10 s', '→, ←'], ['Volume', '↑, ↓'], ['Rechercher', '/'], ['File, paroles', 'Q, L'], ['Lecteur plein écran', 'F'], ['Fermer', 'Échap']].map(([a, b]) => row(a, '', `<span>${b.split(', ').map(k => `<kbd>${k}</kbd>`).join(' ')}</span>`)).join('')}</div></div>`;
}

/* ---------- Sources (administrateurs) ---------- */
const SOURCES = {
  slskd: { icon: 'music', name: 'Soulseek, avec slskd', what: 'Recherche et télécharge titre par titre.', url: 'http://slskd:5030', key: 'Clé d\'API', keyHelp: 'Dans slskd : fichier de configuration, web.authentication.api_keys.', login: true },
  prowlarr: { icon: 'search', name: 'Prowlarr', what: 'Cherche des torrents dans les indexeurs que tu y as choisis. Va avec qBittorrent.', url: 'http://prowlarr:9696', key: 'Clé d\'API', keyHelp: 'Dans Prowlarr : Settings, General, API Key.' },
  qbittorrent: { icon: 'down', name: 'qBittorrent', what: 'Télécharge les torrents trouvés par Prowlarr.', url: 'http://qbittorrent:8080', login: true, path: true },
  audiobookshelf: { icon: 'mic', name: 'Podcasts, avec Audiobookshelf', what: 'Écoute et ajoute des podcasts.', url: 'http://audiobookshelf:80', key: 'Clé d\'API', keyHelp: 'Dans Audiobookshelf : Settings, API Keys.', login: true },
};
const TIER_NAMES = { soulseek: 'Soulseek', torrents: 'Torrents', extra: 'Commande externe' };
let srcCfg = null;
async function renderSources(serial) {
  srcCfg = await api('/api/admin/sources');
  if (serial !== undefined && serial !== viewSerial) return;
  document.getElementById('mainView').innerHTML = `<div class="set"><h1>Sources</h1>
    <p style="color:var(--muted);margin:10px 0 22px;line-height:1.5">Tout est éteint au départ. Branche les services que tu utilises déjà. Tu restes responsable de ce que tu télécharges : respecte le droit d'auteur de ton pays.</p>
    ${Object.keys(SOURCES).map(srcCard).join('')}
    <h2>Ordre des sources</h2><p style="color:var(--muted);margin-bottom:10px">Pour chaque titre demandé, @@NOM@@ essaie la première source, puis la suivante si rien ne convient.</p>
    <div class="panelbox" id="srcOrder">${srcOrder()}</div></div>`;
}
function srcCard(id) {
  const d = SOURCES[id], c = srcCfg[id], kept = 'Déjà enregistré, laisse vide pour le garder';
  const field = (n, label, val, type, ph, help) => `<label class="field">${label}<input class="input" name="${n}" type="${type}" value="${esc(val)}" placeholder="${esc(ph)}" autocomplete="${type === 'password' ? 'new-password' : 'off'}" spellcheck="false" />${help ? `<small>${help}</small>` : ''}</label>`;
  const login = d.login ? field('user', 'Nom d\'utilisateur', c.user, 'text', '') + field('password', 'Mot de passe', '', 'password', c.hasPassword ? kept : '') : '';
  return `<form class="src ${c.enabled ? 'on' : ''}" id="src-${id}" onsubmit="srcSave(event,'${id}')"><header><span class="ico">${ic(d.icon)}</span><div><h3>${d.name}</h3><p>${d.what}</p></div>
    <input type="checkbox" class="sw" name="enabled" aria-label="Activer ${d.name}" ${c.enabled ? 'checked' : ''} onchange="srcSwitch('${id}',this)" /></header>
    <div class="more"><div class="fields">${field('url', 'Adresse', c.url, 'text', d.url)}
      ${d.key ? field('key', d.key, '', 'password', c.hasKey ? kept : '', d.keyHelp) : login}
      ${d.path ? field('path', 'Dossier d\'arrivée, vu par qBittorrent', srcCfg.torrentPath, 'text', '/downloads/torrents') : ''}</div>
    ${d.key && login ? `<details ${c.hasPassword && !c.hasKey ? 'open' : ''}><summary>Se connecter avec un nom et un mot de passe à la place</summary><div class="fields">${login}</div></details>` : ''}
    <div class="acts"><button class="btn btn-primary">Enregistrer</button><button type="button" class="btn btn-ghost" onclick="srcTest('${id}')">Tester la connexion</button>
      ${c.url ? `<button type="button" class="btn btn-ghost" onclick="srcForget('${id}')">Effacer</button>` : ''}</div></div>
    <div class="say" role="status" hidden></div></form>`;
}
/* Allumer montre les champs ; éteindre une source déjà enregistrée s'applique tout de suite. */
function srcSwitch(id, box) {
  const f = document.getElementById('src-' + id);
  f.classList.toggle('on', box.checked); f.querySelector('.say').hidden = true;
  if (!box.checked && srcCfg[id].enabled) f.requestSubmit();
  else if (box.checked) f.elements.url.focus({ preventScroll: true });
}
const srcOrder = () => srcCfg.order.filter(t => t !== 'extra' || srcCfg.extra).map((t, i, l) => `<div class="src-order"><span class="rank" style="font-family:Titre;font-weight:700;color:var(--muted)">${i + 1}</span><b>${TIER_NAMES[t]}</b>
  <button class="act" title="Monter" aria-label="Monter ${TIER_NAMES[t]}" onclick="srcMove('${t}',-1)" ${i ? '' : 'disabled'}>${ic('up')}</button><button class="act" title="Descendre" aria-label="Descendre ${TIER_NAMES[t]}" onclick="srcMove('${t}',1)" ${i < l.length - 1 ? '' : 'disabled'}>${ic('dn')}</button></div>`).join('');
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
