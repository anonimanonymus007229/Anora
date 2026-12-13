const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const send = (message) => api.runtime.sendMessage(message);

function say(text, error = false) {
  $('message').textContent = text ?? '';
  $('message').className = error ? 'error' : '';
}

function describe(signedIn, shared, result) {
  if (!signedIn) return 'Not signed in in this browser';
  if (!shared) return 'Not shared';
  if (result && result !== 'ok') return result;
  return 'Shared with Sonora';
}

async function refresh() {
  const s = await send({ type: 'status' });
  $('app').textContent = s.app === 'running' ? 'App running' : 'App closed';
  $('app').className = s.app === 'running' ? 'badge on' : 'badge';
  $('pairing').hidden = s.paired;
  $('paired').hidden = !s.paired;
  $('share-youtube').checked = s.shareYouTube;
  $('share-spotify').checked = s.shareSpotify;
  const result = s.last?.result ?? {};
  $('yt-state').textContent = describe(s.browser.youtube, s.shareYouTube, result.youtube);
  $('sp-state').textContent = describe(s.browser.spotify, s.shareSpotify, result.spotify);
  if (s.paired && s.last && !s.last.ok) say(s.last.error, true);
  if (!s.paired) {
    const asks = {
      waiting: 'Waiting for you to choose Allow in Sonora…',
      refused: 'Sonora turned pairing down. Ask again, or use a code.',
      expired: 'Nobody answered in Sonora. Ask again.',
    };
    $('ask-state').textContent =
      s.app !== 'running' ? 'Open Sonora, and this extension asks it to pair.' : (s.asking ? asks.waiting : asks[s.pairAsk?.state] ?? 'Asking Sonora to pair…');
    $('ask').disabled = s.app !== 'running' || s.asking;
  }
}

$('ask').addEventListener('click', async () => {
  say('');
  const pending = send({ type: 'ask' });
  setTimeout(refresh, 300);
  const r = await pending;
  if (r.ok) say('Paired. Sonora is signed in with this browser.');
  else if (r.error) say(r.error, true);
  refresh();
});

// While an ask waits on the app, keep the popup's words current.
setInterval(refresh, 2000);

$('pair-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  say('Pairing…');
  const r = await send({ type: 'pair', code: $('code').value.replace(/\D/g, '') });
  if (r.ok) {
    say('Paired. Sonora is signed in with this browser.');
    $('code').value = '';
  } else say(r.error, true);
  refresh();
});

$('sync').addEventListener('click', async () => {
  const r = await send({ type: 'sync' });
  say(r.ok ? 'Synced.' : r.error, !r.ok);
  refresh();
});

$('unpair').addEventListener('click', async () => {
  await send({ type: 'unpair' });
  say('Unpaired. Sonora keeps its current sign-in until you sign out there.');
  refresh();
});

for (const [id, service] of [['share-youtube', 'youtube'], ['share-spotify', 'spotify']]) {
  $(id).addEventListener('change', async (event) => {
    await send({ type: 'share', service, on: event.target.checked });
    refresh();
  });
}

refresh();
