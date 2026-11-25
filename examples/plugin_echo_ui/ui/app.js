// The echo plugin's frame (never shipped): exercises every part of window.naru
// and shows what a sandboxed frame cannot do. Shared by index.html and panel.html.
// naru.surface, route and theme are set once the page answered the hello.
const naru = await window.naru.ready;
const $ = (id) => document.getElementById(id);
let n = 0;

$('surface').textContent = naru.surface;
$('route').textContent = JSON.stringify(naru.route);
naru.onRoute((r) => { $('route').textContent = JSON.stringify(r); });

function paintTheme(theme) {
  if (!theme) return;
  const names = Object.keys(theme);
  for (const k of names) document.documentElement.style.setProperty(k, theme[k]);
  $('theme').textContent = names.length + ' variables';
}
paintTheme(naru.theme);
naru.onTheme(paintTheme);

async function call() {
  n += 1;
  const params = n === 1 ? { hello: 'world' } : { hello: 'world', n };
  try {
    $('result').textContent = JSON.stringify(await naru.call('echo', params));
  } catch (e) {
    $('result').textContent = 'error ' + e.code + ': ' + e.message;
  }
}
$('call').onclick = call;
$('crash').onclick = async () => {
  try { await naru.call('exit', {}); } catch (e) { $('result').textContent = 'error ' + e.code + ': ' + e.message; }
};
$('setroute').onclick = () => naru.setRoute('deep/link');
call();

// A frame must not reach the app's API: opaque origin and connect-src 'none'.
fetch('/api/projects')
  .then(() => { $('fetch').textContent = 'NOT BLOCKED'; })
  .catch(() => { $('fetch').textContent = 'blocked'; });
