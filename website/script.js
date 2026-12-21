// Anora's site. Everything on the page is made up: the albums, their covers
// (drawn here as SVG), the artists and the lyrics. The window in "The app" is
// a working copy of the real one, built from its sizes, colours and icons.
(() => {
  'use strict';
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => [...el.querySelectorAll(s)];
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
  const icon = (name, cls = '') => (window.ICONS[name] || '').replace('<svg', `<svg class="ic ${cls}" aria-hidden="true"`);
  const fmt = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;

  // ------------------------------------------------------------------ albums
  // Real albums, with their covers from Apple's catalogue. Only the four demo
  // songs further down have lyrics, and those songs and artists are made up.
  const ALBUMS = window.ALBUM_DATA;
  const find = (artist, title) => ALBUMS.find((x) => x.artist.includes(artist) && x.title === title);
  // Shown first: Home, the colour shelf, the download fan.
  const FEAT = [['Frank Ocean', 'channel ORANGE'], ['SZA', 'SOS'], ['Drake', 'ICEMAN'], ['Playboi Carti', 'Whole Lotta Red'], ['9mice', 'ORPHEUS'], ['Kai Angel', 'Heavy Metal 2'],
    ['Frank Ocean', 'Blonde'], ['Tyler', 'CHROMAKOPIA'], ['Kendrick Lamar', 'GNX'], ['Travis Scott', 'UTOPIA'], ['Ken Carson', 'A Great Chaos'], ['9mice', '9mm']].map(([ar, t]) => find(ar, t));
  const DEMO = [
    { id: 'dust', title: 'Dust & Radio', artist: 'Mirage Hour', year: 2024, style: 'sun', c: ['#2a0f3d', '#ff8a5b', '#ff3f8e'] },
    { id: 'under', title: 'Undertow', artist: 'Pale Atlas', year: 2023, style: 'rain', c: ['#0e1a3d', '#3fc6d6', '#21508f'] },
    { id: 'night', title: 'NIGHT SHIFT', artist: 'Kilo Ferro', year: 2025, style: 'type', c: ['#d8261f', '#140606', '#ffd9c9'] },
    { id: 'paper', title: 'Paper Moons', artist: 'Esme Hart', year: 2022, style: 'split', c: ['#f1e6cf', '#1d2b53', '#e8b04a'] },
  ];
  const byId = Object.fromEntries([...ALBUMS, ...DEMO].map((a) => [a.id, a]));
  let uid = 0;
  // Apple and Spotify both serve smaller copies of the same cover.
  const sized = (u, px) => u.replace('600x600bb', `${px}x${px}bb`)
    .replace('ab67616d0000b273', px <= 64 ? 'ab67616d00004851' : px <= 300 ? 'ab67616d00001e02' : 'ab67616d0000b273');
  function cover(a, { px = 300, eager = false } = {}) {
    if (a.img) return `<img src="${sized(a.img, px)}" alt="" decoding="async"${eager ? '' : ' loading="lazy"'} />`;
    const k = `c${uid++}`;
    const [c1, c2, c3] = a.c;
    const t = esc(a.title.toUpperCase()), ar = esc(a.artist.toUpperCase());
    const label = (fill) => `<text x="7" y="93" font-family="DM Sans, sans-serif" font-weight="700" font-size="4.6" letter-spacing=".5" fill="${fill}">${ar}</text>`;
    let body = '';
    switch (a.style) {
      case 'sun':
        body = `<defs><linearGradient id="${k}s" x2="0" y2="1"><stop offset="0" stop-color="${c1}"/><stop offset=".5" stop-color="#b3346f"/><stop offset=".8" stop-color="${c2}"/><stop offset="1" stop-color="#ffc07a"/></linearGradient><linearGradient id="${k}u" x2="0" y2="1"><stop offset="0" stop-color="#ffe0a0"/><stop offset="1" stop-color="${c3}"/></linearGradient><clipPath id="${k}c"><rect width="100" height="64"/></clipPath></defs>
          <rect width="100" height="100" fill="url(#${k}s)"/><g clip-path="url(#${k}c)"><circle cx="50" cy="62" r="24" fill="url(#${k}u)"/><g fill="#b3346f"><rect y="50" width="100" height="1.6"/><rect y="54" width="100" height="2"/><rect y="58" width="100" height="2.6"/></g></g>
          <path d="M0 66 Q22 58 44 66 T100 63 V100 H0Z" fill="#3b1336"/><path d="M0 76 Q30 68 58 77 T100 74 V100 H0Z" fill="#240b26"/>
          <path d="M70 76 v-14 a3 3 0 0 1 6 0 v4 h3 v-6 a2.4 2.4 0 0 1 4.8 0 v9 a3 3 0 0 1 -3 3 h-4.8 v4z" fill="#140712"/>${label('#ffd3c0')}`;
        break;
      case 'rain':
        body = `<defs><linearGradient id="${k}s" x2="1" y2="1"><stop offset="0" stop-color="${c1}"/><stop offset=".6" stop-color="${c3}"/><stop offset="1" stop-color="${c2}"/></linearGradient><radialGradient id="${k}g" cx=".35" cy=".35"><stop offset="0" stop-color="#fff" stop-opacity=".55"/><stop offset="1" stop-color="#9fe8f0" stop-opacity="0"/></radialGradient></defs>
          <rect width="100" height="100" fill="url(#${k}s)"/><g stroke="#bff3f8" stroke-opacity=".35" stroke-width=".5">${Array.from({ length: 26 }, (_, i) => { const x = (i * 37) % 100, y = (i * 53) % 90; return `<line x1="${x}" y1="${y}" x2="${x - 4}" y2="${y + 10}"/>`; }).join('')}</g>
          <circle cx="56" cy="46" r="26" fill="url(#${k}g)" stroke="#d9fbff" stroke-opacity=".5" stroke-width=".6"/>${label('#cdf6fb')}`;
        break;
      case 'type':
        body = `<rect width="100" height="100" fill="${c1}"/><text x="-2" y="44" font-family="DM Sans, sans-serif" font-weight="800" font-size="30" letter-spacing="-2" fill="${c2}">${t.split(' ')[0]}</text><text x="-2" y="72" font-family="DM Sans, sans-serif" font-weight="800" font-size="30" letter-spacing="-2" fill="${c2}">${t.split(' ')[1] || ''}</text><rect x="70" y="80" width="22" height="10" fill="${c3}"/>${label(c2)}`;
        break;
      case 'split':
        body = `<rect width="100" height="100" fill="${c1}"/><path d="M0 100 L100 30 V100Z" fill="${c2}"/><circle cx="68" cy="30" r="13" fill="${c3}"/><circle cx="74" cy="26" r="11" fill="${c1}"/><text x="7" y="16" font-family="DM Sans, sans-serif" font-style="italic" font-weight="500" font-size="9" fill="${c2}">${esc(a.title)}</text>${label(c1)}`;
        break;
    }
    return `<svg viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg" preserveAspectRatio="xMidYMid slice">${body}</svg>`;
  }
  function palette(a) {
    if (a.c) return Promise.resolve(a.c);
    return (a.cp ??= new Promise((done) => {
      const im = new Image();
      im.crossOrigin = 'anonymous';
      im.onerror = () => done((a.c = ['#1c1c1e', '#48484a', '#2c2c2e']));
      im.onload = () => {
        const cv = document.createElement('canvas');
        cv.width = cv.height = 12;
        const g = cv.getContext('2d');
        g.drawImage(im, 0, 0, 12, 12);
        const d = g.getImageData(0, 0, 12, 12).data, px = [];
        for (let i = 0; i < d.length; i += 4) {
          const [r, gr, b] = [d[i], d[i + 1], d[i + 2]], hi = Math.max(r, gr, b), lo = Math.min(r, gr, b);
          px.push({ r, g: gr, b, l: (hi + lo) / 510, s: hi ? (hi - lo) / hi : 0 });
        }
        // Average a group, and keep it below 70% lightness so white covers still wash dark.
        const avg = (list) => {
          const n = list.length, k = Math.min(1, 0.7 / Math.max(0.01, list.reduce((t, p) => t + p.l, 0) / n));
          return `rgb(${['r', 'g', 'b'].map((c) => Math.round((list.reduce((t, p) => t + p[c], 0) / n) * k)).join(',')})`;
        };
        const byL = [...px].sort((x, y) => x.l - y.l), vivid = [...px].sort((x, y) => y.s * y.l - x.s * x.l);
        done((a.c = [avg(byL.slice(0, 40)), avg(vivid.slice(0, 12)), avg(byL.slice(70, 110))]));
      };
      im.src = sized(a.img, 64);
    }));
  }
  const art = (a, cls = '', opts) => `<span class="art ${cls}">${cover(a, opts)}</span>`;

  // ------------------------------------------------------------------ made-up songs. Four have timed lyrics.
  const LYRICS = {
    signal: [
      [0, 3.2, '', { gap: true }],
      [3.2, 7.4, 'Static on the dashboard, nineteen miles from home'],
      [7.6, 11.6, 'Every station fading but the one that brought us here'],
      [10.9, 12.6, '(brought us here)', { bg: true }],
      [12.8, 15.6, "Turn it up, the desert's humming"],
      [15.8, 19.6, 'every syllable exactly where it should be'],
      [20.0, 23.6, 'I can hear you through the interference', { side: 'right' }],
      [23.8, 27.0, "sing it back, the next line's yours", { side: 'right' }],
      [27.2, 30.0, '', { gap: true }],
      [30.0, 33.6, 'Hold the note until the morning'],
      [33.0, 34.8, '(until the morning)', { bg: true }],
      [35.0, 39.6, 'Low signal, still I find you'],
    ],
    glass: [
      [0, 2.5, '', { gap: true }],
      [2.5, 6.2, 'Rain writes on the window in a language I can read'],
      [6.4, 9.8, "Forecast says you're leaving, but the sky is wearing blue"],
      [10.0, 13.4, 'Ooh, the thunder keeps a perfect count', { side: 'right' }],
      [13.6, 17.2, 'every drop is landing on the beat', { side: 'right' }],
      [16.8, 18.4, '(on the beat)', { bg: true, side: 'right' }],
      [18.6, 21.0, '', { gap: true }],
      [21.0, 25.0, 'Glass weather, nothing breaks tonight'],
      [25.2, 29.4, 'Unbelievably, the clouds hold still'],
      [29.6, 33.4, 'Glass weather, stay a little while'],
    ],
    shift: [
      [0, 2.0, '', { gap: true }],
      [2.0, 5.2, 'Clock in at midnight, neon on the floor'],
      [5.4, 8.6, 'Somebody singing through the kitchen door'],
      [8.0, 9.6, '(through the door)', { bg: true }],
      [9.8, 13.0, "We don't sleep, we just change the station"],
      [13.2, 16.8, 'Night shift, night shift, nothing on the line'],
      [17.0, 20.6, "I'll be home by sunrise, everything's fine", { side: 'right' }],
      [20.8, 24.0, 'Night shift, keep the radio on'],
    ],
    moons: [
      [0, 2.8, '', { gap: true }],
      [2.8, 6.6, 'Cut a moon from paper, pin it to the wall'],
      [6.8, 10.4, "Say it's only lamplight, say it's nothing at all"],
      [10.6, 14.2, 'But I can see the tide come in', { side: 'right' }],
      [14.4, 18.0, 'every time you laugh like that', { side: 'right' }],
      [17.6, 19.2, '(laugh like that)', { bg: true }],
      [19.4, 23.4, 'Paper moons, they never fall'],
      [23.6, 27.6, 'Hang them up, remember us'],
    ],
  };
  const lenOf = (lines) => Math.ceil(lines[lines.length - 1][1] + 2.5);
  const S = (title, album, lyrics, explicit = false, len = 0) => ({ title, album, lyrics, explicit, len: lyrics ? lenOf(LYRICS[lyrics]) : len });
  const SONGS = [S('Low Signal', byId.dust, 'signal'), S('Glass Weather', byId.under, 'glass'), S('Night Shift', byId.night, 'shift', true), S('Paper Moons', byId.paper, 'moons')];
  for (const a of ALBUMS) a.songs = a.tracks.map(([t, len, e]) => SONGS[SONGS.push(S(t, a, null, e, len)) - 1]);
  const T = (album, track) => FEAT[album].songs[track];
  SONGS.forEach((s, i) => { s.i = i; });

  // ------------------------------------------------------------------ the lyrics, as Anora shows them
  function timeWords(start, end, text) {
    const words = text.split(' ');
    const weight = words.map((w) => w.replace(/[^\p{L}\p{N}]/gu, '').length + 1 + (/[,.]$/.test(w) ? 2 : 0));
    const total = weight.reduce((a, b) => a + b, 0);
    let at = start;
    return words.map((w, i) => {
      const d = ((end - start) * weight[i]) / total;
      const word = { text: w, start: at, end: at + d * 0.92 };
      at += d;
      return word;
    });
  }
  /** A lyrics column in `view`: build it for a song, then render it at any time `t`. */
  function lyricsView(view, col, onSeek) {
    let lines = [], active = -1;
    return {
      load(key) {
        col.innerHTML = ''; active = -1;
        lines = (key ? LYRICS[key] : []).map(([start, end, text, o = {}]) => {
          const el = document.createElement('div');
          const line = { start, end, el, gap: !!o.gap, bg: !!o.bg, words: [], dots: [] };
          if (o.gap) {
            el.className = 'gap';
            for (let k = 0; k < 3; k++) line.dots.push(el.appendChild(document.createElement('i')));
          } else {
            el.className = `ln${o.bg ? ' bg' : ''}${o.side === 'right' ? ' right' : ''}`;
            for (const w of timeWords(start, end, text)) {
              const span = document.createElement('span');
              let letters = null;
              if (w.text.replace(/[^\p{L}]/gu, '').length >= 8) {
                span.className = 'w rise';
                letters = [...w.text].map((ch) => { const i = document.createElement('i'); i.textContent = ch; return span.appendChild(i); });
              } else {
                span.className = 'w'; span.textContent = w.text;
              }
              el.append(span, ' ');
              line.words.push({ ...w, el: span, letters });
            }
            if (onSeek) el.addEventListener('click', () => onSeek(start));
          }
          col.append(el);
          return line;
        });
        if (!lines.length) col.innerHTML = '<p class="instrumental">Lyrics for real songs aren’t in this demo. Low Signal, Glass Weather, Night Shift and Paper Moons have made-up ones to show.</p>';
      },
      render(t, force = false) {
        if (!lines.length) { col.style.transform = 'none'; return; }
        let a = 0;
        lines.forEach((l, i) => { if (!l.bg && l.start <= t) a = i; });
        const mains = lines.flatMap((l, i) => (l.bg ? [] : [i]));
        lines.forEach((l, i) => {
          if (l.gap) {
            const p = clamp((t - l.start) / (l.end - l.start), 0, 1);
            l.dots.forEach((d, k) => d.style.setProperty('--q', clamp(p * 3 - k, 0, 1).toFixed(3)));
            l.el.style.opacity = i === a ? 1 : 0.3;
            return;
          }
          if (l.bg) l.el.classList.toggle('open', t >= l.start - 0.2 && t < l.end + 0.6);
          else {
            const d = Math.abs(mains.indexOf(i) - mains.indexOf(a));
            l.el.style.opacity = d === 0 ? 1 : Math.max(0.3, 0.75 - d * 0.15);
            l.el.style.filter = d === 0 || still ? 'none' : `blur(${Math.min(2.5, d * 0.8)}px)`;
          }
          const lit = i === a || (t >= l.start && t < l.end + 0.6);
          for (const w of l.words) {
            const p = lit ? clamp((t - w.start) / Math.max(0.05, w.end - w.start), 0, 1) : t > l.end ? 1 : 0;
            if (w.letters) {
              w.letters.forEach((ch, k) => {
                const q = clamp(p * w.letters.length - k, 0, 1);
                ch.style.setProperty('--q', q.toFixed(3));
                ch.classList.toggle('s', q >= 1 || q <= 0);
              });
            } else w.el.style.setProperty('--p', p.toFixed(3));
          }
        });
        if (a !== active || force) {
          active = a;
          col.style.transform = `translateY(${view.clientHeight * 0.32 - lines[a].el.offsetTop}px)`;
        }
      },
    };
  }

  /** Runs `step(dt)` every frame while `el` is on screen and the tab is visible. */
  function whileVisible(el, step) {
    let on = false, seen = false, raf = 0, last = 0;
    const frame = (now) => { step(Math.min(0.1, Math.max(0, (now - last) / 1000))); last = now; raf = requestAnimationFrame(frame); };
    const sync = () => {
      const want = seen && !document.hidden && !still;
      if (want === on) return;
      on = want;
      if (on) { last = performance.now(); raf = requestAnimationFrame(frame); } else cancelAnimationFrame(raf);
    };
    new IntersectionObserver(([e]) => { seen = e.isIntersecting; sync(); }, { threshold: 0.15 }).observe(el);
    document.addEventListener('visibilitychange', sync);
  }

  // ------------------------------------------------------------------ hero: a wall of covers
  const wall = $('#wall');
  const spread = (from) => ALBUMS.filter((_, i) => i % 9 === from).slice(0, 18);
  const rows = [FEAT, spread(2), spread(6)];
  wall.innerHTML = rows.map((r, i) => `<div class="wall-row${i % 2 ? ' rev' : ''}"><div class="wall-track">${[...r, ...r].map((a) => art(a, '', { eager: true })).join('')}</div></div>`).join('');

  // ------------------------------------------------------------------ the app
  const win = $('#win');
  const NAV = [
    [null, [['search', 'nav-search', 'Search'], ['home', 'nav-home', 'Home'], ['new', 'nav-new', 'New']]],
    ['Library', [['recent', 'nav-recently-added', 'Recently Added'], ['artists', 'nav-artists', 'Artists'], ['albums', 'nav-albums', 'Albums'], ['songs', 'nav-songs', 'Songs'], ['mfy', 'nav-made-for-you', 'Made for You']]],
    ['Playlists', [['playlists', 'nav-all-playlists', 'All Playlists'], ['liked', 'lucide-list-music', 'Liked Music'], ['drive', 'lucide-list-music', 'Late Drive']]],
    ['This Computer', [['local', 'lucide-folder', 'On This Computer'], ['downloaded', 'lucide-download', 'Downloaded'], ['history', 'lucide-history', 'History']]],
  ];
  const app = {
    view: 'home', album: null, query: '',
    queue: [], qi: -1, t: 0, playing: false, shuffle: false, repeat: 0,
    liked: new Set([0, 3, 9]), full: false, upnext: false, history: [],
  };
  const cur = () => SONGS[app.queue[app.qi]];

  win.innerHTML = `
    <aside class="sb">
      <div class="sb-logo"><img src="assets/logo.png" alt="" width="22" height="22" />Anora</div>
      ${NAV.map(([head, items]) => `${head ? `<p class="sb-head">${head}</p>` : ''}${items.map(([id, ic, label]) => `<button class="sb-item" data-view="${id}">${icon(ic)}<span>${label}</span></button>`).join('')}`).join('')}
      <p class="sb-head">Spotify ${icon('brand-si-spotify', 'spot')}</p>
      <button class="sb-item" data-view="spotify">${icon('lucide-list-music')}<span>Imported: Gym</span></button>
      <div class="sb-user"><span class="avatar">Y</span><span>you</span>${icon('lucide-settings')}</div>
    </aside>
    <div class="mainwrap">
      <div class="wc" aria-hidden="true"><i>${icon('window-minus')}</i><i>${icon('window-square')}</i><i>${icon('window-x')}</i></div>
      <div class="main" id="main"></div>
      <aside class="upnext" id="upnext" aria-label="Up Next"></aside>
      <div class="bar" id="bar">
        <div class="bar-ctl">
          <button class="b sm" data-act="shuffle" aria-label="Shuffle">${icon('t-shuffle')}</button>
          <button class="b" data-act="prev" aria-label="Previous">${icon('t-backward')}</button>
          <button class="b play" data-act="play" aria-label="Play">${icon('t-play')}</button>
          <button class="b" data-act="next" aria-label="Next">${icon('t-forward')}</button>
          <button class="b sm" data-act="repeat" aria-label="Repeat">${icon('t-repeat')}</button>
        </div>
        <div class="bar-now">
          <span class="bar-art" id="barArt"></span>
          <span class="bar-text"><b id="barTitle">Not playing</b><small id="barArtist">Pick a song</small></span>
          <i class="bar-prog"><i id="barFill"></i></i>
        </div>
        <div class="bar-end">
          <button class="b sm" data-act="like" aria-label="Favourite">${icon('t-star')}</button>
          <button class="b sm" aria-label="More">${icon('lucide-more-horizontal')}</button>
          <button class="b sm" data-act="lyrics" aria-label="Lyrics">${icon('t-lyrics')}</button>
          <button class="b sm" data-act="upnext" aria-label="Up Next">${icon('t-up-next')}</button>
          <button class="b sm" aria-label="Volume">${icon('t-volume')}</button>
        </div>
      </div>
    </div>
    <div class="fs" id="fs" aria-hidden="true">
      <div class="fs-bg" id="fsBg"></div>
      <div class="fs-top">
        <button class="b" data-act="close" aria-label="Close the player">${icon('lucide-chevron-down')}</button>
        <i class="grip"></i>
        <span class="wc in">${icon('lucide-maximize')}<i>${icon('window-minus')}</i><i>${icon('window-square')}</i><i>${icon('window-x')}</i></span>
      </div>
      <div class="fs-left">
        <span class="fs-art" id="fsArt"></span>
        <div class="fs-meta"><span><b id="fsTitle"></b><small id="fsSub"></small></span>
          <button class="b sm round" data-act="like" aria-label="Favourite">${icon('t-star')}</button><button class="b sm" aria-label="More">${icon('lucide-more-horizontal')}</button></div>
        <div class="fs-seek" id="fsSeek"><i id="fsFill"></i></div>
        <div class="fs-times"><span id="fsNow">0:00</span><span id="fsLeft">-0:00</span></div>
        <div class="fs-ctl">
          <button class="b sm" data-act="shuffle" aria-label="Shuffle">${icon('t-shuffle')}</button>
          <button class="b lg" data-act="prev" aria-label="Previous">${icon('t-backward')}</button>
          <button class="b xl play" data-act="play" aria-label="Play">${icon('t-play')}</button>
          <button class="b lg" data-act="next" aria-label="Next">${icon('t-forward')}</button>
          <button class="b sm" data-act="repeat" aria-label="Repeat">${icon('t-repeat')}</button>
        </div>
      </div>
      <div class="fs-lyr" id="fsLyr"><div class="fs-col" id="fsCol"></div></div>
      <button class="b fs-corner l" data-act="lyrics" aria-label="Hide lyrics">${icon('t-lyrics-active')}</button>
      <span class="fs-corner r">${icon('t-volume')}${icon('t-up-next')}</span>
    </div>`;

  const main = $('#main', win);
  const fsLyrics = lyricsView($('#fsLyr', win), $('#fsCol', win), (t) => { app.t = t; setPlaying(true); paint(true); });

  // --- pages
  const row = (s, list) => `<button class="row" data-song="${s.i}" data-list="${list}">${art(s.album, 'sm')}<span class="row-t"><b>${esc(s.title)}${s.explicit ? '<i class="e">E</i>' : ''}</b><small>${esc(s.album.artist)}</small></span><span class="dots">${icon('lucide-more-horizontal')}</span></button>`;
  const tile = (a, sub) => `<button class="tile" data-album="${a.id}">${art(a, 'lg')}<b>${esc(a.title)}</b><small>${sub}</small></button>`;
  const songsTable = (list, key) => `<div class="tbl">${list.map((s, n) => `<button class="tr${cur() === s ? ' on' : ''}" data-song="${s.i}" data-list="${key}"><span class="n">${n + 1}</span>${art(s.album, 'sm')}<span class="tt"><b>${esc(s.title)}${s.explicit ? '<i class="e">E</i>' : ''}</b></span><span>${esc(s.album.artist)}</span><span>${esc(s.album.title)}</span><span class="d">${fmt(s.len)}</span></button>`).join('')}</div>`;
  const LISTS = {
    mixes: () => [SONGS[0], T(0, 1), T(1, 0), T(3, 2), SONGS[1], T(2, 0), T(4, 0), T(5, 0), SONGS[2], T(6, 0), T(7, 1), SONGS[3]],
    all: () => SONGS.slice(0, 300), // shortcut: first 300 of ~5,000 songs; page it if the full list is wanted
    liked: () => SONGS.filter((s) => app.liked.has(s.i)),
    search: () => SONGS.filter((s) => `${s.title} ${s.album.artist} ${s.album.title}`.toLowerCase().includes(app.query.toLowerCase())).slice(0, 100),
    album: () => SONGS.filter((s) => s.album === app.album),
    history: () => app.history.map((i) => SONGS[i]),
    drive: () => [T(6, 0), T(0, 2), T(1, 1), T(9, 0), T(8, 0), T(6, 3)],
    gym: () => [T(3, 0), T(10, 0), T(5, 1), T(11, 0), T(9, 2), T(4, 1)],
  };
  function page() {
    const v = app.view;
    $$('.sb-item', win).forEach((b) => b.classList.toggle('on', b.dataset.view === v || (v === 'album' && b.dataset.view === 'albums')));
    let h = '';
    if (v === 'home') {
      h = `<h1>Home</h1>
        <h2>Song mixes</h2><div class="mixes">${LISTS.mixes().map((s) => row(s, 'mixes')).join('')}</div>
        <p class="kicker">YOU</p><h2 class="tight">Listen again</h2><div class="tiles">${FEAT.slice(0, 5).map((a) => tile(a, `Album • ${esc(a.artist)}`)).join('')}</div>
        <h2>Albums for you</h2><div class="tiles">${FEAT.slice(5).map((a) => tile(a, `Album • ${esc(a.artist)}`)).join('')}</div>`;
    } else if (v === 'search') {
      h = `<h1>Search</h1><label class="search">${icon('nav-search')}<input id="q" placeholder="Artists, songs, albums" value="${esc(app.query)}" autocomplete="off" /></label>
        <div id="results">${app.query ? (LISTS.search().length ? songsTable(LISTS.search(), 'search') : '<p class="empty">Nothing matches that. Try “Carti” or “Heavy Metal”.</p>') : `<h2>Browse</h2><div class="tiles">${ALBUMS.map((a) => tile(a, esc(a.artist))).join('')}</div>`}</div>`;
    } else if (v === 'albums' || v === 'recent' || v === 'new' || v === 'mfy') {
      const title = { albums: 'Albums', recent: 'Recently Added', new: 'New', mfy: 'Made for You' }[v];
      const list = v === 'recent' ? [...ALBUMS].reverse() : v === 'new' ? ALBUMS.filter((a) => a.year >= 2024) : ALBUMS;
      h = `<h1>${title}</h1><div class="tiles grid">${list.map((a) => tile(a, v === 'mfy' ? 'Mix • Made for you' : `${esc(a.artist)} • ${a.year}`)).join('')}</div>`;
    } else if (v === 'artists') {
      const lead = (a) => a.artist.split(' & ')[0];
      const seen = [...new Map(ALBUMS.map((a) => [lead(a), a])).values()];
      h = `<h1>Artists</h1><div class="tiles grid">${seen.map((a) => `<button class="tile artist" data-album="${a.id}">${art(a, 'lg round')}<b>${esc(lead(a))}</b><small>Artist</small></button>`).join('')}</div>`;
    } else if (v === 'album') {
      const a = app.album, list = LISTS.album();
      const total = list.reduce((s, x) => s + x.len, 0);
      h = `<div class="alb">${art(a, 'xl')}<div><p class="kicker">ALBUM</p><h1>${esc(a.title)}</h1><p class="alb-by">${esc(a.artist)}</p><p class="alb-meta">${a.year} • ${list.length} songs • ${fmt(total)}</p>
        <div class="alb-btns"><button class="keybtn" data-play-list="album">${icon('t-play')}Play</button><button class="ghostbtn" data-shuffle-list="album">${icon('t-shuffle')}Shuffle</button></div></div></div>${songsTable(list, 'album')}`;
    } else {
      const map = { songs: ['Songs', 'all'], liked: ['Liked Music', 'liked'], drive: ['Late Drive', 'drive'], spotify: ['Imported: Gym', 'gym'], history: ['History', 'history'], playlists: ['All Playlists', null], local: ['On This Computer', null], downloaded: ['Downloaded', null] };
      const [title, key] = map[v];
      if (key) {
        const list = LISTS[key]();
        h = `<h1>${title}</h1>${list.length ? songsTable(list, key) : `<p class="empty">${v === 'history' ? 'Songs you play show up here.' : 'Nothing here yet. Star a song from the player.'}</p>`}`;
      } else if (v === 'playlists') {
        h = `<h1>All Playlists</h1><div class="tiles grid">${[['Liked Music', 'liked', 7], ['Late Drive', 'drive', 0], ['Imported: Gym', 'spotify', 2]].map(([n, view, ai]) => `<button class="tile" data-goto="${view}">${art(FEAT[ai], 'lg')}<b>${n}</b><small>Playlist</small></button>`).join('')}</div>`;
      } else {
        h = `<h1>${title}</h1><p class="empty">${v === 'local' ? 'Add folders in Settings and Anora scans them, covers and tags included. (Not in this demo.)' : 'Downloaded songs play without a connection. (Not in this demo.)'}</p>`;
      }
    }
    main.innerHTML = h;
    main.scrollTop = 0;
    const q = $('#q', main);
    if (q) {
      q.focus({ preventScroll: true });
      q.setSelectionRange(q.value.length, q.value.length);
      q.addEventListener('input', () => {
        app.query = q.value;
        $('#results', main).innerHTML = app.query ? (LISTS.search().length ? songsTable(LISTS.search(), 'search') : '<p class="empty">Nothing matches that. Try “Carti” or “Heavy Metal”.</p>') : `<h2>Browse</h2><div class="tiles">${ALBUMS.map((a) => tile(a, esc(a.artist))).join('')}</div>`;
      });
    }
  }
  const go = (v) => { app.view = v; page(); };

  // --- playback
  function playList(key, start = 0, shuffled = false) {
    let list = LISTS[key]().map((s) => s.i);
    let at = start;
    if (shuffled || app.shuffle) {
      const first = list[start];
      list = list.filter((i) => i !== first).sort(() => Math.random() - 0.5);
      list.unshift(first); at = 0;
      if (shuffled) app.shuffle = true;
    }
    app.queue = list; app.qi = at; startSong();
  }
  function startSong() {
    app.t = 0;
    const s = cur();
    app.history = [s.i, ...app.history.filter((i) => i !== s.i)].slice(0, 30);
    fsLyrics.load(s.lyrics);
    $('#barArt', win).innerHTML = cover(s.album, { px: 100, eager: true });
    $('#fsArt', win).innerHTML = cover(s.album, { px: 600, eager: true });
    $('#barTitle', win).innerHTML = `${esc(s.title)}${s.explicit ? '<i class="e">E</i>' : ''}`;
    $('#barArtist', win).textContent = s.album.artist;
    $('#fsTitle', win).innerHTML = `${esc(s.title)}${s.explicit ? '<i class="e">E</i>' : ''}`;
    $('#fsSub', win).textContent = `${s.album.artist} · ${s.album.title}`;
    palette(s.album).then(([c1, c2, c3]) => { if (cur() === s) $('#fsBg', win).style.background = `radial-gradient(60% 70% at 20% 30%, ${c2}, transparent 70%), radial-gradient(60% 70% at 85% 70%, ${c3}, transparent 70%), radial-gradient(80% 80% at 50% 100%, ${c1}, transparent 80%)`; });
    setPlaying(true);
    $$('.tr', main).forEach((r) => r.classList.toggle('on', +r.dataset.song === s.i));
    renderUpNext();
    paint(true);
  }
  function setPlaying(on) {
    if (app.qi < 0) return;
    app.playing = on;
    $$('[data-act="play"]', win).forEach((b) => { b.innerHTML = icon(on ? 't-pause' : 't-play'); b.setAttribute('aria-label', on ? 'Pause' : 'Play'); });
  }
  function skip(dir) {
    if (app.qi < 0) return;
    if (dir < 0 && app.t > 3) { app.t = 0; paint(true); return; }
    let n = app.qi + dir;
    if (n >= app.queue.length) { if (app.repeat === 1) n = 0; else { setPlaying(false); app.t = 0; paint(true); return; } }
    if (n < 0) n = 0;
    app.qi = n; startSong();
  }
  function paint(force = false) {
    const s = cur();
    if (!s) return;
    const p = (app.t / s.len) * 100;
    $('#barFill', win).style.width = `${p}%`;
    $('#fsFill', win).style.width = `${p}%`;
    $('#fsNow', win).textContent = fmt(app.t);
    $('#fsLeft', win).textContent = `-${fmt(s.len - app.t)}`;
    if (app.full) fsLyrics.render(app.t, force);
  }
  function renderUpNext() {
    const box = $('#upnext', win);
    if (app.qi < 0) { box.innerHTML = '<h3>Up Next</h3><p class="empty">Nothing queued.</p>'; return; }
    const rest = app.queue.slice(app.qi + 1);
    box.innerHTML = `<h3>Playing</h3>${row(cur(), 'queue')}<h3>Up Next</h3>${rest.length ? rest.map((i) => row(SONGS[i], 'queue')).join('') : '<p class="empty">That was the last song.</p>'}`;
  }
  function syncButtons() {
    $$('[data-act="shuffle"]', win).forEach((b) => b.classList.toggle('lit', app.shuffle));
    $$('[data-act="repeat"]', win).forEach((b) => { b.classList.toggle('lit', app.repeat > 0); b.innerHTML = icon(app.repeat === 2 ? 't-repeat-one' : 't-repeat'); });
    const liked = app.qi >= 0 && app.liked.has(cur().i);
    $$('[data-act="like"]', win).forEach((b) => { b.innerHTML = icon(liked ? 't-star-filled' : 't-star'); b.classList.toggle('lit', liked); });
    $$('[data-act="lyrics"]', win).forEach((b) => b.classList.toggle('lit', app.full));
    $('[data-act="upnext"]', win).classList.toggle('lit', app.upnext);
  }
  function openFull(on) {
    app.full = on;
    const fs = $('#fs', win);
    fs.classList.toggle('open', on);
    fs.setAttribute('aria-hidden', !on);
    if (on) { paint(true); requestAnimationFrame(() => fsLyrics.render(app.t, true)); }
    syncButtons();
  }

  // --- input
  win.addEventListener('click', (e) => {
    const t = e.target.closest('button, .fs-seek, .bar-now');
    if (!t || !win.contains(t)) return;
    if (t.dataset.view) return go(t.dataset.view);
    if (t.dataset.goto) return go(t.dataset.goto);
    if (t.dataset.album) { app.album = byId[t.dataset.album]; return go('album'); }
    if (t.dataset.song) {
      const key = t.dataset.list;
      if (key === 'queue') { const at = app.queue.indexOf(+t.dataset.song); if (at >= 0) { app.qi = at; startSong(); } return; }
      const list = LISTS[key]().map((s) => s.i);
      return playList(key, Math.max(0, list.indexOf(+t.dataset.song)));
    }
    if (t.dataset.playList) return playList(t.dataset.playList, 0);
    if (t.dataset.shuffleList) { playList(t.dataset.shuffleList, Math.floor(Math.random() * LISTS[t.dataset.shuffleList]().length), true); return syncButtons(); }
    if (t.classList.contains('fs-seek')) {
      const r = t.getBoundingClientRect();
      if (cur()) { app.t = clamp((e.clientX - r.left) / r.width, 0, 1) * cur().len; paint(true); }
      return;
    }
    if (t.classList.contains('bar-now')) { if (cur()) openFull(true); return; }
    switch (t.dataset.act) {
      case 'play': if (app.qi < 0) playList('mixes', 0); else setPlaying(!app.playing); break;
      case 'prev': skip(-1); break;
      case 'next': skip(1); break;
      case 'shuffle': app.shuffle = !app.shuffle; break;
      case 'repeat': app.repeat = (app.repeat + 1) % 3; break;
      case 'like': if (cur()) { const i = cur().i; app.liked.has(i) ? app.liked.delete(i) : app.liked.add(i); if (app.view === 'liked') page(); } break;
      case 'lyrics': if (app.qi < 0) playList('mixes', 0); openFull(!app.full); break;
      case 'close': openFull(false); break;
      case 'upnext': app.upnext = !app.upnext; $('#upnext', win).classList.toggle('open', app.upnext); renderUpNext(); break;
      default: return;
    }
    syncButtons();
  });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && app.full) openFull(false); });

  whileVisible($('#stage'), (dt) => {
    if (!app.playing || !cur()) return;
    app.t += dt;
    if (app.t >= cur().len) {
      if (app.repeat === 2) { app.t = 0; fsLyrics.render(0, true); } else return skip(1);
    }
    paint();
  });

  // The window is drawn at its real size, 1280 × 800, and scaled to fit.
  const stage = $('#stage');
  const fit = () => {
    const k = Math.min(1, stage.clientWidth / 1280);
    win.style.transform = `scale(${k})`;
    stage.style.height = `${800 * k}px`;
  };
  new ResizeObserver(fit).observe(stage);
  page(); syncButtons(); renderUpNext();
  // Ready with a song, paused, so the bar isn't empty.
  app.queue = LISTS.mixes().map((s) => s.i); app.qi = 0; startSong(); setPlaying(false); syncButtons();

  // ------------------------------------------------------------------ lyrics section: plays by itself
  {
    const card = $('#lyricCard');
    const lv = lyricsView($('#lcView'), $('#lcCol'));
    const order = [SONGS[0], SONGS[3], SONGS[1], SONGS[2]];
    let n = 0, t = 0;
    const load = () => {
      const s = order[n];
      lv.load(s.lyrics); t = 0;
      $('#lcArt').innerHTML = cover(s.album);
      $('#lcTitle').textContent = s.title;
      $('#lcArtist').textContent = s.album.artist;
      const [c1, c2, c3] = s.album.c;
      $('#lcBg').style.background = `radial-gradient(60% 60% at 20% 20%, ${c2}, transparent 70%), radial-gradient(60% 60% at 90% 90%, ${c3}, transparent 70%), ${c1}`;
      lv.render(still ? 8 : 0, true);
    };
    load();
    whileVisible(card, (dt) => {
      t += dt;
      if (t >= order[n].len) { n = (n + 1) % order.length; load(); }
      lv.render(t);
    });
    addEventListener('resize', () => lv.render(t, true));
  }
  $('#sources').innerHTML = ['lrc.red', 'BiniLyrics', 'BetterLyrics', 'BetterLyrics Portato', 'LyricsPlus', 'Unison', 'AMLL TTML DB', 'Spicy Lyrics', 'NetEase Cloud Music', 'PetitLyrics', 'KuGou', 'LRCLIB', 'YouTube Music', 'YouTube captions', 'Genius']
    .map((p) => `<li>${p}</li>`).join('');

  // ------------------------------------------------------------------ the player wears the album
  {
    const shelf = $('#shelf');
    const picks = FEAT.slice(0, 7);
    shelf.innerHTML = picks.map((a, i) => `<button class="shelf-item" data-i="${i}" aria-label="${esc(a.title)} by ${esc(a.artist)}">${cover(a, { eager: true })}</button>`).join('');
    let at = 0, auto = !still, timer = 0;
    const pick = (i) => {
      at = i;
      palette(picks[i]).then(([c1, c2, c3]) => { if (at === i) $('#tintBg').style.background = `radial-gradient(50% 60% at 25% 40%, ${c2}, transparent 70%), radial-gradient(50% 60% at 80% 60%, ${c3}, transparent 70%), radial-gradient(70% 70% at 50% 100%, ${c1}, transparent 80%)`; });
      $$('.shelf-item', shelf).forEach((b, k) => { b.classList.toggle('on', k === i); b.setAttribute('aria-pressed', k === i); });
      $('#shelfNow').innerHTML = `<b>${esc(picks[i].title)}</b> · ${esc(picks[i].artist)}`;
    };
    shelf.addEventListener('click', (e) => { const b = e.target.closest('.shelf-item'); if (!b) return; auto = false; clearInterval(timer); pick(+b.dataset.i); });
    pick(0);
    new IntersectionObserver(([e]) => {
      clearInterval(timer);
      if (e.isIntersecting && auto) timer = setInterval(() => pick((at + 1) % picks.length), 3200);
    }, { threshold: 0.3 }).observe(shelf);
  }

  // ------------------------------------------------------------------ sound card drawings
  {
    const bars = (seed, from, to, y, cls) => Array.from({ length: 22 }, (_, i) => {
      const x = from + ((to - from) * i) / 22;
      const h = 8 + Math.abs(Math.sin(i * 1.7 + seed) * 22) + (i % 3) * 3;
      return `<rect x="${x.toFixed(1)}" y="${(y - h / 2).toFixed(1)}" width="2.6" height="${h.toFixed(1)}" rx="1.3" class="${cls}"/>`;
    }).join('');
    $('.wa').innerHTML = bars(1, 8, 100, 40, 'a');
    $('.wb').innerHTML = bars(4, 100, 192, 40, 'b');
    $('.beats').innerHTML = bars(2, 8, 130, 28, 'a') + bars(5, 70, 192, 54, 'b') + Array.from({ length: 6 }, (_, i) => `<line x1="${70 + i * 12}" y1="6" x2="${70 + i * 12}" y2="74" class="beat"/>`).join('');
    $('.eqd').innerHTML = [[6, 52], [30, 36], [64, 40], [100, 52], [120, 44], [160, 24], [194, 30]].map(([x, y]) => `<circle cx="${x}" cy="${y}" r="4"/>`).join('');
  }

  // ------------------------------------------------------------------ features
  $('#feats').innerHTML = [
    ['brand-si-spotify', 'Spotify, matched', 'Your playlists and liked songs, found on YouTube Music and played from there.'],
    ['nav-home', 'YouTube Music, all of it', 'Home, mixes, albums, artists, playlists, your library and history.'],
    ['lucide-folder', 'Your own files', 'Point it at folders and it scans them, covers and tags included.'],
    ['lucide-download', 'Downloads', 'Saved with tags and artwork embedded, for when you’re offline.'],
    ['t-up-next', 'Up Next, by hand', 'Drag a song from anywhere into the queue, at any spot.'],
    ['nav-search', 'One search', 'Songs, albums, artists and playlists in one place.'],
    ['lucide-history', 'Scrobbling', 'Last.fm and ListenBrainz. A pause doesn’t cost you the scrobble, and you can fix a song’s title, artist or album first.'],
    ['brand-si-discord', 'Discord status', 'Through your local Discord app. It never asks for your Discord token.'],
    ['lucide-maximize', 'Full screen', 'F11 for the full-screen player, Esc to put it away.'],
    ['lucide-settings', 'Starts with Windows', 'Optional. It can wait quietly in the notification area.'],
    ['t-volume', 'Volume normalisation', 'Optional, using YouTube’s own loudness figures.'],
    ['lucide-monitor', 'Picks up where you left off', 'Your queue is still there when you open it again.'],
  ].map(([ic, h, p]) => `<li>${icon(ic)}<div><h3>${h}</h3><p>${p}</p></div></li>`).join('');

  // ------------------------------------------------------------------ FAQ: answers slide open and shut
  for (const d of $$('.faq details')) {
    const p = $('p', d);
    const ease = 'cubic-bezier(.32,.72,0,1)';
    let anim = null;
    $('summary', d).addEventListener('click', (e) => {
      if (still) return;
      e.preventDefault();
      const h = d.open ? p.offsetHeight : 0; // where it is now, even mid-animation
      anim?.cancel();
      if (d.open && !d.dataset.closing) {
        d.dataset.closing = '1';
        anim = p.animate([{ height: `${h}px`, opacity: 1 }, { height: '0px', opacity: 0 }], { duration: 300, easing: ease, fill: 'forwards' });
        anim.onfinish = () => { d.open = false; d.removeAttribute('data-closing'); anim.cancel(); anim = null; };
      } else {
        d.removeAttribute('data-closing');
        d.open = true;
        anim = p.animate([{ height: `${h}px`, opacity: 0 }, { height: `${p.offsetHeight}px`, opacity: 1 }], { duration: 420, easing: ease });
        anim.onfinish = () => { anim = null; };
      }
    });
  }

  // ------------------------------------------------------------------ download covers fan
  $('#dlCovers').innerHTML = [FEAT[4], FEAT[1], FEAT[0], FEAT[3], FEAT[7]].map((a) => art(a, '', { eager: true })).join('');
})();
