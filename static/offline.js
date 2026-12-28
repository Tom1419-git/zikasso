/* Encrypted, explicitly selected offline music. No service-worker media cache. */
(() => {
  'use strict';
  const DB = 'app-offline-v1', VERSION = 1, CHUNK = 1024 * 1024;
  const MAX_TRACK = 512 * 1024 * 1024;
  const enc = new TextEncoder(), dec = new TextDecoder();
  let dbPromise, unlocked = null;
  const random = n => crypto.getRandomValues(new Uint8Array(n));
  function db() {
    if (!dbPromise) dbPromise = new Promise((resolve, reject) => {
      const r = indexedDB.open(DB, VERSION);
      r.onupgradeneeded = () => {
        const d = r.result;
        d.createObjectStore('profiles', {keyPath:'owner'});
        d.createObjectStore('tracks', {keyPath:['owner','id']});
        d.createObjectStore('lists', {keyPath:['owner','id']});
        d.createObjectStore('chunks', {keyPath:['owner','id','version','index']});
      };
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error);
      r.onblocked = () => reject(new Error('Stockage occupé dans un autre onglet'));
    });
    return dbPromise;
  }
  async function request(store, mode, action) {
    const d = await db();
    return new Promise((resolve, reject) => {
      const tx = d.transaction(store, mode), r = action(tx.objectStore(store));
      let value;
      r.onsuccess = () => { value = r.result; };
      r.onerror = () => reject(r.error);
      tx.oncomplete = () => resolve(value);
      tx.onabort = () => reject(tx.error || new Error('Écriture interrompue'));
      tx.onerror = () => reject(tx.error);
    });
  }
  const get = (s,k) => request(s,'readonly', o => o.get(k));
  const put = (s,v) => request(s,'readwrite', o => o.put(v));
  const del = (s,k) => request(s,'readwrite', o => o.delete(k));
  const all = (s,range) => request(s,'readonly', o => o.getAll(range));
  function requireKey() { if (!unlocked) throw new Error('Déverrouille le mode hors ligne'); return unlocked; }
  async function derive(pin,salt) {
    if (pin.length < 8) throw new Error('Choisis un code d’au moins 8 caractères');
    const material = await crypto.subtle.importKey('raw',enc.encode(pin),'PBKDF2',false,['deriveKey']);
    return crypto.subtle.deriveKey({name:'PBKDF2',hash:'SHA-256',salt,iterations:310000},material,{name:'AES-GCM',length:256},false,['encrypt','decrypt']);
  }
  async function seal(key, bytes, context) {
    const iv = random(12);
    return { iv, data:await crypto.subtle.encrypt({name:'AES-GCM',iv,additionalData:enc.encode(context)},key,bytes) };
  }
  async function open(key, record, context) {
    return crypto.subtle.decrypt({name:'AES-GCM',iv:record.iv,additionalData:enc.encode(context)},key,record.data);
  }
  const context = (...parts) => JSON.stringify(parts);
  async function unlock(owner,pin,create) {
    if (!owner || owner.length > 150) throw new Error('Compte invalide');
    let profile = await get('profiles',owner);
    if (!profile && !create) throw new Error('Aucune musique hors ligne pour ce compte');
    if (!profile) {
      const salt = random(16), key = await derive(pin,salt);
      const check = await seal(key,enc.encode('offline profile v1'),context(owner,'profile'));
      profile = {owner,salt,check}; await put('profiles',profile);
      unlocked = {owner,key}; return;
    }
    const key = await derive(pin,profile.salt);
    let check;
    try { check = dec.decode(await open(key,profile.check,context(owner,'profile'))); }
    catch { throw new Error('Code incorrect'); }
    if (check !== 'offline profile v1') throw new Error('Code incorrect');
    unlocked = {owner,key};
  }
  async function profiles() { return (await all('profiles')).map(x => x.owner).sort(); }
  const ownerRange = owner => IDBKeyRange.bound([owner,''],[owner,'\uffff']);
  async function listPlaylists() {
    const {owner,key} = requireKey();
    const rows = await all('lists',ownerRange(owner));
    const result=[];
    for (const r of rows) result.push(JSON.parse(dec.decode(await open(key,r.payload,context(owner,'list',r.id)))));
    return result;
  }
  async function loadPlaylist(id) {
    const {owner,key} = requireKey(), row=await get('lists',[owner,id]);
    if (!row) throw new Error('Playlist absente');
    const list=JSON.parse(dec.decode(await open(key,row.payload,context(owner,'list',id))));
    const tracks=[];
    for (const sid of list.ids) {
      const t=await get('tracks',[owner,sid]);
      if (!t) throw new Error('Téléchargement incomplet');
      tracks.push(JSON.parse(dec.decode(await open(key,t.payload,context(owner,'track',sid)))));
    }
    return {id:list.id,name:list.name,tracks};
  }
  async function removeChunks(owner,id,version) {
    const d=await db();
    return new Promise((resolve,reject) => {
      const tx=d.transaction('chunks','readwrite'), store=tx.objectStore('chunks');
      const range=IDBKeyRange.bound([owner,id,version,0],[owner,id,version,Number.MAX_SAFE_INTEGER]);
      const r=store.openCursor(range);
      r.onsuccess=()=>{const c=r.result;if(c){c.delete();c.continue();}};
      r.onerror=()=>reject(r.error);tx.oncomplete=()=>resolve();tx.onerror=()=>reject(tx.error);tx.onabort=()=>reject(tx.error);
    });
  }
  async function verifyIdentity(owner) {
    const r = await fetch('/api/me',{cache:'no-store',credentials:'same-origin',redirect:'error'});
    if (!r.ok || (await r.json()).username !== owner) throw new Error('La session a changé : reconnecte-toi');
  }
  async function saveTrack(track, progress) {
    const session=requireKey(), {owner,key}=session, id=String(track.id || '');
    if (!id) throw new Error('Titre invalide');
    const old=await get('tracks',[owner,id]);
    if (old) { await open(key,old.payload,context(owner,'track',id)); return; }
    await verifyIdentity(owner);
    const url='/api/stream/'+encodeURIComponent(id);
    const resp=await fetch(url,{cache:'no-store',credentials:'same-origin',redirect:'error'});
    const contentType=(resp.headers.get('content-type') || '').split(';')[0].toLowerCase();
    if (!resp.ok || !resp.body || (!contentType.startsWith('audio/') && contentType !== 'application/octet-stream')) throw new Error('Flux audio indisponible');
    const announced=Number(resp.headers.get('content-length') || 0);
    if (announced > MAX_TRACK) throw new Error('Titre trop volumineux pour le stockage hors ligne');
    const estimate=await navigator.storage?.estimate?.();
    if (announced && estimate?.quota && estimate.quota-estimate.usage < announced*1.15) throw new Error('Espace insuffisant sur cet appareil');
    const version=Array.from(random(16),x=>x.toString(16).padStart(2,'0')).join('');
    const reader=resp.body.getReader(); let index=0, bytes=0;
    try {
      while (true) {
        const {done,value}=await reader.read(); if (done) break;
        for (let pos=0;pos<value.byteLength;pos+=CHUNK) {
          if (unlocked !== session) throw new Error('Session hors ligne verrouillée');
          const chunk=value.subarray(pos,Math.min(pos+CHUNK,value.byteLength)); bytes+=chunk.byteLength;
          if (bytes > MAX_TRACK) throw new Error('Titre trop volumineux');
          const payload=await seal(key,chunk,context(owner,'chunk',id,version,index));
          await put('chunks',{owner,id,version,index,payload}); index++;
          if (progress) progress(bytes,announced);
        }
      }
      if (!bytes || (announced && bytes !== announced)) throw new Error('Téléchargement incomplet');
      await verifyIdentity(owner);
      const metadata={id,title:String(track.title||''),artist:String(track.artist||''),album:String(track.album||''),duration:Number(track.duration||0),suffix:String(track.suffix||''),bitDepth:Number(track.bitDepth||0),samplingRate:Number(track.samplingRate||0),bitRate:Number(track.bitRate||0),contentType,version,count:index,bytes};
      const payload=await seal(key,enc.encode(JSON.stringify(metadata)),context(owner,'track',id));
      await put('tracks',{owner,id,payload});
    } catch (e) {
      try { await reader.cancel(); } catch {}
      try { await removeChunks(owner,id,version); } catch {}
      throw e;
    }
  }
  async function savePlaylist(list, progress) {
    const session=requireKey(), {owner,key}=session;
    await verifyIdentity(owner);
    if (!list || !list.id || !Array.isArray(list.entry) || !list.entry.length) throw new Error('Playlist vide');
    const ids=[];
    for (let i=0;i<list.entry.length;i++) {
      const track=list.entry[i];
      if (progress) progress(i,list.entry.length,track.title || '');
      await saveTrack(track);
      if (unlocked !== session) throw new Error("Session hors ligne verrouillée");
      ids.push(String(track.id));
    }
    await verifyIdentity(owner);
    if (unlocked !== session) throw new Error("Session hors ligne verrouillée");
    const metadata={id:String(list.id),name:String(list.name||'Playlist'),ids};
    const payload=await seal(key,enc.encode(JSON.stringify(metadata)),context(owner,'list',metadata.id));
    await put('lists',{owner,id:metadata.id,payload});
  }
  async function objectUrl(id) {
    const {owner,key}=requireKey(), row=await get('tracks',[owner,id]);
    if (!row) throw new Error('Titre absent hors ligne');
    const meta=JSON.parse(dec.decode(await open(key,row.payload,context(owner,'track',id))));
    const chunks=await all('chunks',IDBKeyRange.bound([owner,id,meta.version,0],[owner,id,meta.version,Number.MAX_SAFE_INTEGER]));
    if (chunks.length !== meta.count) throw new Error('Téléchargement incomplet');
    const parts=[];
    for (let i=0;i<chunks.length;i++) {
      if (chunks[i].index !== i) throw new Error('Téléchargement incomplet');
      parts.push(await open(key,chunks[i].payload,context(owner,'chunk',id,meta.version,i)));
    }
    return URL.createObjectURL(new Blob(parts,{type:meta.contentType}));
  }
  async function removePlaylist(id) {
    const {owner,key}=requireKey(), row=await get('lists',[owner,id]);
    if (!row) return;
    const list=JSON.parse(dec.decode(await open(key,row.payload,context(owner,'list',id))));
    await del('lists',[owner,id]);
    const keep=new Set((await listPlaylists()).flatMap(x=>x.ids));
    for (const trackId of new Set(list.ids)) {
      if (keep.has(trackId)) continue;
      const track=await get('tracks',[owner,trackId]);
      if (!track) continue;
      const meta=JSON.parse(dec.decode(await open(key,track.payload,context(owner,'track',trackId))));
      await del('tracks',[owner,trackId]);
      await removeChunks(owner,trackId,meta.version);
    }
  }
  async function removeAll() {
    const {owner}=requireKey(), d=await db();
    for (const name of ['tracks','lists','chunks']) {
      await new Promise((resolve,reject)=>{
        const tx=d.transaction(name,'readwrite'), r=tx.objectStore(name).openCursor();
        r.onsuccess=()=>{ const c=r.result; if(c){if(c.value.owner===owner)c.delete();c.continue();} };
        r.onerror=()=>reject(r.error);tx.oncomplete=()=>resolve();tx.onerror=()=>reject(tx.error);tx.onabort=()=>reject(tx.error);
      });
    }
    await del('profiles',owner); unlocked=null;
  }
  window.AppOffline = Object.freeze({unlock,profiles,listPlaylists,loadPlaylist,savePlaylist,objectUrl,removePlaylist,removeAll,lock:()=>{unlocked=null;},owner:()=>unlocked?.owner||null});
})();
