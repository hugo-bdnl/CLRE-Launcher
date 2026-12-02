// Pont entre l'interface et le cœur Rust (Tauri) : expose window.launcher, la même API que
// l'ancien preload Electron, pour que l'interface n'ait pas à changer.
// - Les appels portés passent par invoke(<commande Rust>).
// - Les appels pas encore portés renvoient une valeur vide ou une erreur claire.
'use strict';
(() => {
  const tauri = window.__TAURI__;
  if (!tauri) { console.error('CLRE : API Tauri absente'); return; }
  const { invoke } = tauri.core;
  const { listen } = tauri.event;

  const call = (cmd, argName) => (arg) => invoke(cmd, argName ? { [argName]: arg } : {});
  const on = (ch) => (fn) => { listen(ch, (e) => fn(e.payload)); };
  const action = (kind) => (key, extra) => invoke('game_action', { key: String(key), kind, extra: extra || null });

  // Appels pas encore portés : valeur neutre si l'interface en a besoin au démarrage, sinon erreur lisible.
  const EMPTY = { inboxGet: [] };
  // Installation GOG / Epic sans leur launcher : mêmes noms côté page, commandes gog_* / epic_* côté cœur
  const store = {};
  for (const p of ['gog', 'epic']) {
    Object.assign(store, {
      [`${p}Status`]: call(`${p}_status`),
      [`${p}Login`]: call(`${p}_login`),
      [`${p}LoginBrowser`]: call(`${p}_login_browser`),
      [`${p}LoginCode`]: call(`${p}_login_code`, 'text'),
      [`${p}Logout`]: call(`${p}_logout`),
      [`${p}Pause`]: call(`${p}_pause`, 'key'),
      [`${p}Resume`]: call(`${p}_resume`, 'key'),
      [`${p}Cancel`]: call(`${p}_cancel`, 'key'),
      [`${p}PickDir`]: call(`${p}_pick_dir`),
    });
  }
  store.epicInstallEgl = call('epic_install_egl', 'key');
  store.downloads = call('downloads');
  const notYet = (name) => () => (name in EMPTY ? Promise.resolve(EMPTY[name]) : Promise.reject(new Error(`Pas encore disponible dans cette version (${name})`)));

  let firstRender = true;
  const api = {
    library: (fresh) => invoke('library', { fresh: fresh === true }).then((lib) => {
      // Premier chargement : ce que la page affiche, dans le journal du cœur (diagnostic sans écran)
      if (firstRender) {
        firstRender = false;
        setTimeout(() => {
          const imgs = [...document.images];
          const broken = imgs.filter((i) => i.complete && !i.naturalWidth).length;
          report(`info: ${lib.games.length} jeux reçus, vue « ${document.querySelector('h1')?.textContent || '?'} », ${document.querySelectorAll('[data-id]').length} éléments de jeu, ${imgs.length} images dont ${broken} cassées`);
          if (window.__CLRE_BOOT__ && window.__CLRE_BOOT__.selfTest) selfTest(lib);
        }, 3000);
      }
      return lib;
    }),
    play: action('play'),
    install: action('install'),
    uninstall: action('uninstall'),
    store: action('store'),
    details: action('details'),
    openStoreHome: call('open_store_home'),
    openUrl: call('open_url', 'url'),
    openFolder: call('open_folder', 'key'),
    getPrefs: call('prefs_get'),
    setPrefs: call('prefs_set', 'patch'),
    getLocal: call('local_get'),
    setLocal: call('local_set', 'local'),
    // Le thème est calculé par le cœur à la création de la fenêtre : rien à attendre au démarrage
    themeBoot: () => window.__CLRE_BOOT__ && window.__CLRE_BOOT__.theme,
    themesList: call('themes_list'),
    themeSet: call('themes_set', 'choice'),
    themeReset: call('themes_reset'),
    themesOpenFolder: call('themes_open_folder'),
    appVersion: call('app_version'),
    artColor: (url) => artColor(url),
    fullscreen: call('fullscreen', 'on'),
    pathForFile: () => '',
    onLibraryChanged: on('library-changed'),
    onRunningChanged: on('running-changed'),
    onThemeChanged: on('theme-changed'),
    onNavigate: on('navigate'),
    onToast: on('toast'),
    onDownloads: on('downloads'),
    onSavesChanged: on('saves-changed'),
    onCrosshairGames: on('crosshair-games'),
    onInbox: on('inbox'),
    // Pages secondaires : historique, fiche Steam, fiche enrichie, gestion des jeux
    sessions: call('sessions'),
    journal: call('journal', 'key'),
    disks: call('disks'),
    screenshots: call('screenshots', 'key'),
    screenshotsAll: call('screenshots_all'),
    openScreenshot: call('open_screenshot', 'file'),
    news: call('news', 'key'),
    newsHome: call('news_home'),
    achievements: call('achievements', 'key'),
    workshop: call('workshop', 'key'),
    openMod: (id) => invoke('open_mod', { id: String(id) }),
    showcase: call('showcase'),
    storeDetails: call('store_details', 'key'),
    pcSpecs: call('pc_specs', 'key'),
    howlong: call('howlong', 'key'),
    pickExe: call('pick_exe'),
    pickImage: call('pick_image'),
    pickFolder: call('pick_folder'),
    addCustom: call('add_custom', 'game'),
    removeCustom: call('remove_custom', 'key'),
    getLaunchOpts: call('get_launch_opts', 'key'),
    setLaunchOpts: (key, opts) => invoke('set_launch_opts', { key: String(key), opts: opts || {} }),
    setCover: call('set_cover', 'key'),
    resetCover: call('reset_cover', 'key'),
    createShortcut: call('create_shortcut', 'key'),
    // Fonctions retirées (amis, soirées, perfs, magasin, story, statut Discord) : sans effet
    openFriends: () => Promise.resolve(),
    presence: () => {},
    onPerfSaved: () => {},
    onPartiesChanged: () => {},
    ...store,
  };

  // Teinte dominante d'une jaquette (la couleur de l'interface suit le jeu affiché).
  // Calculée dans la page sur une vignette 32×32 : par tranches de teinte de 15°, pondérées par
  // la saturation et la luminosité ; les pixels gris ou sombres ne comptent pas.
  const tints = new Map();
  function artColor(url) {
    if (typeof url !== 'string' || !/^(https:|http:\/\/steamart\.localhost\/)/.test(url)) return Promise.resolve(null);
    if (tints.has(url)) return Promise.resolve(tints.get(url));
    return new Promise((resolve) => {
      const img = new Image();
      img.crossOrigin = 'anonymous';
      img.onerror = () => resolve(null);
      img.onload = () => {
        let out = null;
        try {
          const c = document.createElement('canvas');
          c.width = c.height = 32;
          const ctx = c.getContext('2d', { willReadFrequently: true });
          ctx.drawImage(img, 0, 0, 32, 32);
          out = dominantHue(ctx.getImageData(0, 0, 32, 32).data);
        } catch { out = null; } // image d'un CDN sans autorisation CORS : pas de teinte
        if (tints.size > 800) tints.clear();
        tints.set(url, out);
        resolve(out);
      };
      img.src = url;
    });
  }
  function dominantHue(px) {
    const bins = Array.from({ length: 24 }, () => ({ w: 0, r: 0, g: 0, b: 0 }));
    for (let i = 0; i < px.length; i += 4) {
      const r = px[i], g = px[i + 1], b = px[i + 2];
      const max = Math.max(r, g, b), min = Math.min(r, g, b);
      const sat = max ? (max - min) / max : 0;
      if (max < 40 || sat < 0.25) continue;
      const d = max - min;
      const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
      const bin = bins[Math.floor(((h * 60 + 360) % 360) / 15)];
      const w = sat * (max / 255);
      bin.w += w; bin.r += r * w; bin.g += g * w; bin.b += b * w;
    }
    const best = bins.reduce((a, b) => (b.w > a.w ? b : a));
    return best.w > 1.5 ? [Math.round(best.r / best.w), Math.round(best.g / best.w), Math.round(best.b / best.w)] : null;
  }

  // Tour automatique de toutes les vues (lancé avec --self-test) : titre affiché et erreurs de chaque vue
  async function selfTest(lib) {
    const wait = (ms) => new Promise((r) => setTimeout(r, ms));
    // Un jeu Steam avec des succès débloqués : il remplit tous les onglets
    const g = lib.games.find((x) => x.store === 'steam' && x.installed && x.ach && x.ach.done) || lib.games.find((x) => x.installed) || lib.games[0];
    const routes = ['home', 'all', 'installed', 'favorites', 'history', 'recap', 'tags', 'storage', 'screenshots', 'downloads', 'showcase', 'journal']
      .map((view) => ({ view }))
      .concat(g ? ['overview', 'achievements', 'news', 'shots', 'sessions', 'journal', 'mods'].map((tab) => ({ view: 'game', id: g.key, tab })) : []);
    for (const route of routes) {
      const errors = [];
      const onErr = (e) => errors.push(e.message || String(e.reason && e.reason.message || e.reason));
      window.addEventListener('error', onErr);
      window.addEventListener('unhandledrejection', onErr);
      try { window.go(route); } catch (e) { errors.push(e.message); }
      await wait(1200);
      window.removeEventListener('error', onErr);
      window.removeEventListener('unhandledrejection', onErr);
      const view = document.getElementById('view');
      const text = (view && view.innerText.replace(/\s+/g, ' ').trim().slice(0, 90)) || '(vide)';
      report(`test: ${route.view}${route.tab ? '/' + route.tab : ''} → ${errors.length ? 'ERREURS ' + errors.join(' | ') : 'ok'} · ${text}`);
    }
    // Appels directs : réponse résumée de chaque commande du cœur
    const calls = [['gogStatus'], ['epicStatus'], ['downloads'], ['sessions'], ['disks'], ['newsHome'], ['screenshotsAll'], ['showcase'], ['journal']];
    if (g) calls.push(['achievements', g.key], ['news', g.key], ['screenshots', g.key], ['workshop', g.key], ['storeDetails', g.key], ['pcSpecs', g.key], ['howlong', g.key], ['getLaunchOpts', g.key]);
    for (const [name, arg] of calls) {
      const t0 = performance.now();
      try {
        const r = await window.launcher[name](arg);
        const sum = Array.isArray(r) ? `${r.length} éléments` : JSON.stringify(r).slice(0, 220);
        report(`test: ${name} → ok en ${Math.round(performance.now() - t0)} ms · ${sum}`);
      } catch (e) { report(`test: ${name} → ERREUR ${e}`); }
    }
    report('test: fin');
    // Dernière étape : fermer la fenêtre, pour vérifier que la vue web est bien libérée
    setTimeout(() => tauri.window.getCurrentWindow().close(), 8000);
  }

  window.launcher = new Proxy(api, { get: (t, k) => (k in t ? t[k] : notYet(String(k))) });
  // Adresse des fichiers d'un thème (servis par le cœur via le protocole clre-theme)
  window.themeFileUrl = (id, file) => `http://clre-theme.localhost/${encodeURIComponent(id)}/${file.split('/').map(encodeURIComponent).join('/')}`;

  // Les erreurs de la page remontent dans le journal du cœur (utile sans outils de développement)
  const report = (msg) => invoke('log_js_error', { msg: String(msg).slice(0, 2000) }).catch(() => {});
  window.addEventListener('error', (e) => report(`${e.message} @ ${e.filename}:${e.lineno}`));
  window.addEventListener('unhandledrejection', (e) => report(`promesse rejetée : ${e.reason && e.reason.message ? e.reason.message : e.reason}`));
})();
