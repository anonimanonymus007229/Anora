// Sonora Desktop Sign-in: hands this browser's YouTube Music and Spotify
// sessions to the Sonora desktop app over 127.0.0.1, so the app needs no
// developer client IDs (desktop-native/crates/auth/src/bridge.rs).
//
// What leaves the browser, and only to the paired app on this computer:
// - YouTube: the Cookie header music.youtube.com would send.
// - Spotify: the sp_dc cookie.
// Nothing is sent anywhere else. Pairing gives this extension a key; every
// hand-off carries it. It pairs by itself: when Sonora is running and this
// browser isn't paired, it asks the app, and the user allows it there. The
// six-digit code Sonora shows still works as the manual way.
//
// It looks in every half minute. When Sonora wants the current login (it just
// started, or YouTube stopped accepting its copy), it is sent straight away,
// so the app signs itself back in instead of showing you signed out.

const api = globalThis.browser ?? globalThis.chrome;

const APP = 'http://127.0.0.1:43118';
const YT_URL = 'https://music.youtube.com/';
const SPOTIFY_URL = 'https://open.spotify.com/';
/** Cookies whose change means a sign-in, sign-out or account switch. */
const YT_SESSION = new Set(['SAPISID', '__Secure-3PAPISID', '__Secure-1PAPISID', 'SID', '__Secure-1PSID', '__Secure-3PSID']);
/** The full cookie set is re-sent this often, so the app's copy keeps up with Google's rotation. */
const REFRESH_MS = 15 * 60_000;

async function settings() {
  const s = await api.storage.local.get(['key', 'shareYouTube', 'shareSpotify', 'last']);
  return {
    key: s.key ?? null,
    shareYouTube: s.shareYouTube ?? true,
    shareSpotify: s.shareSpotify ?? true,
    last: s.last ?? null,
  };
}

/**
 * The browser's YouTube login: the Cookie header when it's complete, `null`
 * when there's none, `undefined` while it's only partly there. A browser
 * clearing its cookies (on exit, or "forget me" for a site) can leave some of
 * them behind for a moment or for good, and those alone don't sign in: so a
 * partial jar is neither handed over nor reported as signed out.
 */
async function youtubeCookie() {
  const all = await api.cookies.getAll({ url: YT_URL }).catch(() => []);
  const has = (name) => all.some((c) => c.name === name && c.value);
  if (has('SAPISID') && (has('__Secure-1PSID') || has('SID'))) return all.map((c) => `${c.name}=${c.value}`).join('; ');
  if (!all.some((c) => YT_SESSION.has(c.name))) return null;
  return undefined;
}

async function spotifyCookie() {
  const c = await api.cookies.get({ url: SPOTIFY_URL, name: 'sp_dc' }).catch(() => null);
  return c?.value || null;
}

/** What the browser is signed in to, for the popup. */
async function browserState() {
  return { youtube: typeof (await youtubeCookie()) === 'string', spotify: (await spotifyCookie()) !== null };
}

async function call(path, { method = 'GET', key = null, body } = {}) {
  const headers = { 'Content-Type': 'application/json' };
  if (key) headers.Authorization = `Bearer ${key}`;
  const response = await fetch(`${APP}${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: 'omit',
    cache: 'no-store',
  });
  const json = await response.json().catch(() => ({}));
  return { status: response.status, json };
}

/** A cheap fingerprint of who is signed in, so unchanged state isn't re-sent every minute. */
function fingerprint(yt, sp, s) {
  const sapisid = yt?.match(/(?:^|; )(?:SAPISID|__Secure-3PAPISID)=([^;]*)/)?.[1] ?? '';
  return [s.shareYouTube ? sapisid : '-', s.shareSpotify ? (sp ?? '') : '-'].join('|');
}

let pushing = null;

/** Sends the sessions to the app. `force` re-sends even when nothing changed. */
async function push(force = false) {
  pushing ??= pushNow(force).finally(() => (pushing = null));
  return pushing;
}

async function pushNow(force) {
  const s = await settings();
  if (!s.key) return { ok: false, state: 'unpaired' };
  const [yt, sp] = await Promise.all([youtubeCookie(), spotifyCookie()]);
  const print = fingerprint(yt, sp, s);
  const stale = !s.last?.ok || Date.now() - (s.last?.at ?? 0) > REFRESH_MS;
  if (!force && !stale && s.last?.print === print) return s.last;
  const body = {
    spotify: s.shareSpotify && sp ? { spDc: sp } : null,
  };
  // A partly cleared YouTube jar (`undefined`) says nothing either way.
  if (yt !== undefined || !s.shareYouTube) body.youtube = s.shareYouTube && yt ? { cookie: yt } : null;
  let last;
  try {
    const { status, json } = await call('/session', { method: 'POST', key: s.key, body });
    // A service the app couldn't use (a network blip on its side) counts as not
    // synced, so it is sent again on the next minute rather than in 15.
    const served = (v) => v === undefined || v === 'ok' || v === 'signed out';
    if (status === 200 && !(served(json.youtube) && served(json.spotify))) {
      last = { ok: false, state: 'error', result: json, error: [json.youtube, json.spotify].filter((v) => !served(v)).join(' · '), at: Date.now() };
    } else if (status === 401) {
      await api.storage.local.remove('key');
      last = { ok: false, state: 'unpaired', error: 'Sonora forgot this browser. Pair again.', at: Date.now() };
    } else if (status === 200) {
      last = { ok: true, state: 'synced', result: json, print, at: Date.now() };
    } else {
      last = { ok: false, state: 'error', error: json.error ?? `HTTP ${status}`, at: Date.now() };
    }
  } catch {
    last = { ok: false, state: 'offline', error: "Sonora isn't running.", at: Date.now() };
  }
  await api.storage.local.set({ last });
  return last;
}

async function pair(code) {
  let response;
  try {
    response = await call('/pair', { method: 'POST', body: { code: String(code).trim() } });
  } catch {
    return { ok: false, error: "Sonora isn't running. Open the app and try again." };
  }
  if (response.status !== 200 || !response.json.key) {
    return { ok: false, error: response.json.error ?? `HTTP ${response.status}` };
  }
  await api.storage.local.set({ key: response.json.key });
  return { ok: true, last: await push(true) };
}

// ---- Pairing by asking -------------------------------------------------------------

/** Holds further automatic asks off after one goes unanswered or is refused. */
const ASK_HOLD_MS = 10 * 60_000;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function browserName() {
  const ua = navigator.userAgent;
  if (/Edg\//.test(ua)) return 'Microsoft Edge';
  if (/OPR\//.test(ua)) return 'Opera';
  if (/Vivaldi\//.test(ua)) return 'Vivaldi';
  if (/Firefox\//.test(ua)) return 'Firefox';
  if (navigator.brave) return 'Brave';
  if (/Chrome\//.test(ua)) return 'Chrome';
  return 'your browser';
}

let asking = null;

/**
 * Asks the running app to pair and waits (up to three minutes) for the user
 * to allow it there. `manual` asks even inside the hold after a refusal.
 */
async function askToPair(manual = false) {
  asking ??= askNow(manual).finally(() => (asking = null));
  return asking;
}

async function askNow(manual) {
  const s = await settings();
  if (s.key) return { ok: true, state: 'paired' };
  const { pairAsk } = await api.storage.local.get('pairAsk');
  if (!manual && pairAsk && pairAsk.state !== 'waiting' && Date.now() - pairAsk.at < ASK_HOLD_MS) {
    return { ok: false, state: pairAsk.state };
  }
  let response;
  try {
    response = await call('/pair/request', { method: 'POST', body: { browser: browserName() } });
  } catch {
    return { ok: false, state: 'offline', error: "Sonora isn't running." };
  }
  if (response.status === 403) {
    await api.storage.local.set({ pairAsk: { state: 'refused', at: Date.now() } });
    return { ok: false, state: 'refused', error: response.json.error ?? 'Sonora turned pairing down.' };
  }
  if (response.status !== 202 || !response.json.request) {
    return { ok: false, state: 'error', error: response.json.error ?? `HTTP ${response.status}` };
  }
  const id = response.json.request;
  await api.storage.local.set({ pairAsk: { state: 'waiting', at: Date.now() } });
  const deadline = Date.now() + 3 * 60_000;
  while (Date.now() < deadline) {
    await sleep(1500);
    let look;
    try {
      look = await call(`/pair/request/${id}`);
    } catch {
      continue;
    }
    const state = look.json.state;
    if (state === 'waiting') continue;
    if (state === 'allowed' && look.json.key) {
      await api.storage.local.set({ key: look.json.key });
      await api.storage.local.remove('pairAsk');
      return { ok: true, state: 'paired', last: await push(true) };
    }
    await api.storage.local.set({ pairAsk: { state: state ?? 'gone', at: Date.now() } });
    return { ok: false, state, error: state === 'refused' ? 'Sonora turned pairing down.' : 'Sonora stopped waiting. Try again.' };
  }
  await api.storage.local.set({ pairAsk: { state: 'expired', at: Date.now() } });
  return { ok: false, state: 'expired', error: 'Nobody answered in Sonora. Try again.' };
}

async function status() {
  const s = await settings();
  let app = 'offline';
  try {
    const { json } = await call('/hello', { key: s.key });
    app = json.app === 'sonora' ? 'running' : 'offline';
    if (app === 'running' && s.key && json.paired === false) {
      await api.storage.local.remove('key');
      s.key = null;
    }
  } catch {
    /* stays offline */
  }
  if (app === 'running' && !s.key) askToPair(false);
  const { pairAsk } = await api.storage.local.get('pairAsk');
  return {
    app,
    paired: !!s.key,
    asking: !!asking || pairAsk?.state === 'waiting',
    pairAsk: pairAsk ?? null,
    shareYouTube: s.shareYouTube,
    shareSpotify: s.shareSpotify,
    browser: await browserState(),
    last: (await settings()).last,
  };
}

// ---- Events --------------------------------------------------------------------------

let debounce = null;
api.cookies.onChanged.addListener(({ cookie }) => {
  const domain = cookie.domain.replace(/^\./, '');
  const youtube = YT_SESSION.has(cookie.name) && /(^|\.)youtube\.com$/.test(domain);
  const spotify = cookie.name === 'sp_dc' && /(^|\.)spotify\.com$/.test(domain);
  if (!youtube && !spotify) return;
  clearTimeout(debounce);
  debounce = setTimeout(() => push(false), 2000);
});

api.alarms.create('sonora-sync', { periodInMinutes: 0.5 });
/**
 * Pairs by asking when unpaired, then hands the sessions over: at once when
 * the app asks for them (`wants`), else when they changed or are 15 minutes old.
 */
async function wake(force) {
  const s = await settings();
  if (s.key && !force) {
    try {
      const { json } = await call('/hello', { key: s.key });
      if (json.app === 'sonora' && json.paired === false) {
        // Sonora forgot this browser (Unpair there): ask again.
        await api.storage.local.remove('key');
        s.key = null;
      } else if (json.wants) {
        force = true;
      }
    } catch {
      return { ok: false, state: 'offline', error: "Sonora isn't running." };
    }
  }
  if (!s.key) {
    const r = await askToPair(false);
    if (!r.ok) return r;
  }
  return push(force);
}

api.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === 'sonora-sync') wake(false);
});
api.runtime.onStartup.addListener(() => wake(true));
api.runtime.onInstalled.addListener(() => wake(true));

api.runtime.onMessage.addListener((message, sender, reply) => {
  // Only this extension's own popup talks to the worker.
  if (sender.id !== api.runtime.id) return false;
  const run = async () => {
    switch (message?.type) {
      case 'status':
        return status();
      case 'pair':
        return pair(message.code);
      case 'ask':
        return askToPair(true);
      case 'sync':
        return push(true);
      case 'share': {
        await api.storage.local.set({ [message.service === 'spotify' ? 'shareSpotify' : 'shareYouTube']: !!message.on });
        return push(true);
      }
      case 'unpair':
        await api.storage.local.remove(['key', 'last']);
        return { ok: true };
      default:
        return { ok: false, error: 'unknown message' };
    }
  };
  run().then(reply, (error) => reply({ ok: false, error: String(error) }));
  return true;
});
