// Tablet settings page: categories on the left, the chosen page on the right.
// State comes from the app (get_state every 1 s, zigbee_status every 5 s while open);
// each page is a function that returns HTML from that state. The right side is only
// redrawn when its HTML changed and no finger, slider or text field is busy, so the
// polling never takes a tap or a half-typed address away.
'use strict';
const $ = id => document.getElementById(id);
const call = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args || {});
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => '&#' + c.charCodeAt(0) + ';');

// ---------- icons ----------
const P = {
  display: '<circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4"/>',
  ha: '<path d="M3.5 11 12 4l8.5 7"/><path d="M5.5 9.5V20h13V9.5"/><path d="M10 20v-5h4v5"/>',
  net: '<path d="M2.5 9a14 14 0 0 1 19 0"/><path d="M5.8 12.4a9.3 9.3 0 0 1 12.4 0"/><path d="M9 15.8a4.6 4.6 0 0 1 6 0"/><circle cx="12" cy="19" r="1" fill="currentColor"/>',
  zigbee: '<circle cx="6" cy="7" r="2.3"/><circle cx="18" cy="7" r="2.3"/><circle cx="12" cy="17.5" r="2.3"/><path d="M8.3 7h7.4M7.1 9l3.8 6.5M16.9 9l-3.8 6.5"/>',
  lock: '<rect x="4.5" y="10.5" width="15" height="10" rx="2.5"/><path d="M8 10.5V7.5a4 4 0 0 1 8 0v3"/>',
  region: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3c2.6 2.6 3.8 5.6 3.8 9s-1.2 6.4-3.8 9c-2.6-2.6-3.8-5.6-3.8-9S9.4 5.6 12 3z"/>',
  system: '<rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9.5" y="9.5" width="5" height="5" rx="1"/><path d="M9 2.5V6M15 2.5V6M9 18v3.5M15 18v3.5M2.5 9H6M2.5 15H6M18 9h3.5M18 15h3.5"/>',
  chev: '<path d="M9 5l7 7-7 7"/>',
  check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
  wifioff: '<path d="M2.5 9a14 14 0 0 1 6-3.2M13.5 5.6a14 14 0 0 1 8 3.4"/><path d="M5.8 12.4a9.3 9.3 0 0 1 3-1.8"/><path d="M3 3l18 18"/><circle cx="12" cy="19" r="1" fill="currentColor"/>',
  eth: '<rect x="4" y="4" width="16" height="13" rx="2"/><path d="M8 17v3h8v-3M8 9h1M11.5 9h1M15 9h1"/>',
  restart: '<path d="M4 12a8 8 0 1 0 2.4-5.7"/><path d="M4 4v4h4"/>',
  power: '<path d="M12 3v8"/><path d="M6.5 6.5a8 8 0 1 0 11 0"/>',
  person: '<circle cx="12" cy="7.5" r="3.8"/><path d="M4.5 20.5c.8-4.2 3.8-6.5 7.5-6.5s6.7 2.3 7.5 6.5"/>',
  led: '<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="4.5"/><path d="M12 1.5v1.5M12 21v1.5M1.5 12H3M21 12h1.5"/>',
  screen: '<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M8.5 20h7M12 16.5V20"/>',
};
const ic = (n, style = '') => `<svg class="i" viewBox="0 0 24 24"${style ? ` style="${style}"` : ''}>${P[n]}</svg>`;
const chev = `<span class="ico">${ic('chev')}</span>`;

// ---------- state ----------
let S = null;          // get_state
let Z = null;          // zigbee_status
let ZI = null, ZN = null, zbErr = '';  // zigbee info, neighbors (only on the Zigbee pages)
let UP = null;         // updates
let cur = 'display', arg = null, topCat = 'display';
let dragging = false, touchUntil = 0, zbBusy = '', lastHtml = '';
let timers = [];

const COUNTRIES = [['DE', 'Germany'], ['AT', 'Austria'], ['CH', 'Switzerland'], ['GB', 'United Kingdom'], ['US', 'United States'], ['00', 'Other country']];
const countryName = c => (COUNTRIES.find(x => x[0] === c) || [c, c])[1];
// person sensor sensitivity: the person score threshold of each level (Advanced sets any value)
const SENS = [['low', 'Low', 0.65], ['medium', 'Medium', 0.5], ['high', 'High', 0.4]];
const sensOf = t => (SENS.find(x => Math.abs(x[2] - t) < 0.005) || [null])[0];
const pct = v => Math.round((v || 0) * 100) + ' %';
// LED ring colours (warm white: about 2700 K on this LED)
const LEDC = [['White', [255, 255, 255]], ['Warm white', [255, 147, 41]], ['Red', [255, 0, 0]], ['Orange', [255, 96, 0]],
  ['Green', [0, 255, 0]], ['Cyan', [0, 255, 255]], ['Blue', [0, 0, 255]], ['Purple', [160, 0, 255]]];
const same = (a, b) => a.every((v, i) => v === b[i]);
const ledName = c => (LEDC.find(x => same(x[1], c)) || ['Custom colour'])[0];
const rgbCss = c => `rgb(${c.join(',')})`;
const ledPct = b => Math.max(1, Math.round(b / 2.55));
// hue 0..359 <-> fully saturated colour
function hueRgb(h) {
  const f = n => { const k = (n + h / 60) % 6; return Math.round(255 * (1 - Math.max(0, Math.min(k, 4 - k, 1)))); };
  return [f(5), f(3), f(1)];
}
function rgbHue([r, g, b]) {
  const mx = Math.max(r, g, b), d = mx - Math.min(r, g, b);
  if (!d) return 0;
  const h = mx === r ? ((g - b) / d) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return Math.round((h * 60 + 360) % 360);
}

// ---------- small helpers ----------
const tap = fn => `class="row tap" onclick="${fn}"`;
function row(title, sub, right = '', attrs = 'class="row"') {
  return `<div ${attrs}><div class="t">${title}${sub ? `<div class="sub">${sub}</div>` : ''}</div>${right}</div>`;
}
const sw = on => `<span class="sw ${on ? 'on' : ''}" role="switch" aria-checked="${!!on}"></span>`;
// segmented control: options [value, label], fn = name of a global function taking the value
const seg = (value, opts, fn) => `<div class="seg">${opts.map(([v, l]) =>
  `<button class="${value === v ? 'on' : ''}" onclick="${fn}(${JSON.stringify(v).replace(/"/g, '&quot;')})">${l}</button>`).join('')}</div>`;
const chip = (k, t) => `<span class="chip ${k}"><i></i>${esc(t)}</span>`;
const group = (t, inner) => `${t ? `<div class="gt">${t}</div>` : ''}<div class="card">${inner}</div>`;
const empty = (icon, h, p) => `<div class="empty">${ic(icon)}<h3>${h}</h3>${p ? `<p>${p}</p>` : ''}</div>`;
const val = v => `<span class="val">${esc(v)}</span>`;
const dot = k => `<span class="dot ${k}"></span>`;
const hex = v => typeof v === 'number' ? '0x' + v.toString(16).toUpperCase().padStart(4, '0') : String(v ?? '–');
const noPrefix = ip => String(ip || '').split('/')[0];
function ago(t) {
  if (t == null) return null;
  const ms = typeof t === 'number' ? (t > 1e12 ? t : t * 1000) : Date.parse(t);
  if (isNaN(ms)) return null;
  const s = Math.max(0, (Date.now() - ms) / 1000);
  return s < 60 ? `${Math.round(s)} s ago` : s < 3600 ? `${Math.round(s / 60)} min ago` : `${(s / 3600).toFixed(1)} h ago`;
}
const gb = b => (b / 1e9).toFixed(1) + ' GB';
function uptime(h) {
  const d = Math.floor(h / 24), hh = Math.floor(h % 24), m = Math.floor((h * 60) % 60);
  return d ? `${d} d ${hh} h` : hh ? `${hh} h ${m} min` : `${m} min`;
}
// signal bars from "-52 dBm" (Wi-Fi) or 0-100 %
function sig(dbm) {
  const v = parseFloat(dbm), n = isNaN(v) ? 0 : v >= -55 ? 4 : v >= -65 ? 3 : v >= -75 ? 2 : 1;
  return `<span class="sig">${[1, 2, 3, 4].map(i => `<i class="${i <= n ? 'on' : ''}" style="height:${6 * i}px"></i>`).join('')}</span>`;
}

// ---------- categories (left) ----------
const zbRunning = () => Z && (Z.active === 'active' || Z.active === 'activating');
const CATS = [
  { id: 'display', name: 'Display', icon: 'display', hue: '#f9a825',
    sum: () => (S.auto && S.lux != null ? `Automatic · ${S.brightness} %` : `${S.brightness} %`) + (S.timeout ? ` · off after ${S.timeout} min` : '') },
  { id: 'led', name: 'LED ring', icon: 'led', hue: '#ec407a', sum: () => {
    const l = S.led;
    if (!l.present) return 'Not found';
    if (!l.on) return dot('') + 'Off';
    return `<span class="dot" style="background:${rgbCss(l.rgb)}"></span>${ledName(l.rgb)} · ${ledPct(l.brightness)} %` + (l.dim ? ' · dims' : '');
  } },
  { id: 'ha', name: 'Home Assistant', icon: 'ha', hue: '#03a9f4',
    sum: () => { let h = S.url; try { h = new URL(S.url).host; } catch (e) { /* keep */ } return esc(h); } },
  { id: 'net', name: 'Network', icon: 'net', hue: '#26a69a', sum: () => {
    const e = S.net.find(n => !n.wifi && n.ip), w = S.net.find(n => n.wifi && n.ssid);
    if (e) return dot('ok') + `Ethernet · ${esc(noPrefix(e.ip))}`;
    if (w) return dot('ok') + `Wi-Fi ${esc(w.ssid)}`;
    return dot('err') + 'Not connected';
  } },
  { id: 'zigbee', name: 'Zigbee', icon: 'zigbee', hue: '#ffb300', sum: () => {
    if (!Z) return '…';
    if (!Z.installed) return 'Not installed';
    if (Z.status && Z.status.state === 'no_radio') return 'No radio';
    if (!zbRunning()) return dot(Z.active === 'failed' ? 'err' : '') + (Z.active === 'failed' ? 'Failed' : 'Off');
    const st = Z.status || {};
    return st.state === 'joined' ? dot('ok') + `Router · joined · channel ${esc(st.channel)}`
      : st.state === 'not_joined' ? dot('warn') + 'Router · not in a network'
      : st.state === 'error' ? dot('err') + 'Router · error' : dot('warn') + 'Router · starting';
  } },
  { id: 'person', name: 'Person sensor', icon: 'person', hue: '#ab47bc', sum: () => {
    const p = S.person, l = p.live;
    if (!p.enabled) return dot('') + 'Off';
    if (!l) return dot('err') + 'Not running';
    if (!l.enabled) return dot('warn') + 'Starting';
    return dot('ok') + (l.room ? (l.near ? 'Someone near' : 'Someone in the room') : 'Nobody seen');
  } },
  { id: 'security', name: 'Security', icon: 'lock', hue: '#ef5350', sum: () => S.pin ? 'PIN on' : 'No PIN' },
  { id: 'region', name: 'Region', icon: 'region', hue: '#5c6bc0', sum: () => countryName(S.country) },
  { id: 'system', name: 'System', icon: 'system', hue: '#78909c',
    sum: () => `${S.temp.toFixed(0)} °C` + (UP ? UP.count ? ` · ${UP.count} update${UP.count > 1 ? 's' : ''}` : ' · up to date' : '') },
];

// ---------- pages (right) ----------
const PAGES = {
  display: () => ({ title: 'Display', html:
    group('', `
      <div class="row col"><div class="t">Brightness<div class="sub">${S.auto && S.lux != null ? 'Moving the slider turns automatic brightness off' : 'Manual level'}</div></div>
        <div class="slider"><input id="bright" type="range" min="1" max="100" value="${S.brightness}" style="--p:${S.brightness}%"
          oninput="bright(this)" onchange="brightDone(this)" aria-label="Brightness"><span class="bv" id="bv">${S.brightness} %</span></div></div>
      ${S.lux == null
        ? row('Automatic brightness', 'No light sensor found', sw(false), 'class="row off"')
        : row('Automatic brightness', 'Follows the light in the room', `<span class="chip"><i></i><span id="luxv">${S.lux.toFixed(S.lux < 10 ? 1 : 0)}</span> lx</span>` + sw(S.auto), tap('setAuto()'))}`) +
    group('Screen off', `
      <div class="row col ${S.touch ? '' : 'off'}"><div class="t">Turn the screen off after
        <div class="sub">${S.touch ? 'without a touch · a touch turns it on again (that touch does not reach Home Assistant)' : 'No touchscreen found: the screen could not be woken up again'}</div></div>
        ${seg(S.timeout, [[0, 'Never'], [1, '1 min'], [2, '2 min'], [5, '5 min'], [10, '10 min'], [30, '30 min'], [60, '60 min']], 'setTimeoutMin')}</div>
      ${row('Turn the screen off now', 'For cleaning the glass · a touch turns it on again',
        `<button class="btn" onclick="call('screen_off')">${ic('screen')} Turn off</button>`, `class="row ${S.touch ? '' : 'off'}"`)}`) }),

  led: () => {
    const l = S.led;
    if (!l.present) return { title: 'LED ring', html: `<div class="card">${empty('led', 'No LED ring found', 'This tablet has no RGB LED ring (/sys/class/leds/rgb:status).')}</div>` };
    const p = ledPct(l.brightness), h = rgbHue(l.rgb);
    return { title: 'LED ring', html:
      group('', row('LED ring', l.on ? `${ledName(l.rgb)} · ${p} %` : 'Off · choosing a colour turns it on',
        `<span class="ledprev" id="ledprev" style="background:${l.on ? rgbCss(l.rgb) : '#333'}"></span>` + sw(l.on), tap('ledSet({ on: !S.led.on })'))) +
      group('Colour', `<div class="row col"><div class="swatches">${LEDC.map(([n, c]) =>
          `<button class="swatch ${same(c, l.rgb) ? 'on' : ''}" onclick="ledSet({ on: true, rgb: [${c}] })"><i style="background:${rgbCss(c)}"></i>${n}</button>`).join('')}</div></div>
        <div class="row col"><div class="t">Any colour<div class="sub">Slide along the colours</div></div>
          <div class="slider"><input id="hue" class="hue" type="range" min="0" max="359" value="${h}"
            oninput="ledHue(this)" onchange="ledHueDone(this)" aria-label="Colour"></div></div>`) +
      group('Brightness', `<div class="row col"><div class="slider"><input id="ledb" type="range" min="1" max="100" value="${p}" style="--p:${p}%"
          oninput="ledBright(this)" onchange="ledBrightDone(this)" aria-label="LED brightness"><span class="bv" id="ledbv">${p} %</span></div></div>`) +
      group('Automatic', row('Dim with the room light', S.lux == null ? 'No light sensor found' : 'Darker in a dark room, up to the brightness above in daylight',
          sw(l.dim), S.lux == null ? 'class="row off"' : tap('ledSet({ dim: !S.led.dim })')) +
        row('Flash when someone comes in', S.person.enabled ? 'Full brightness for 2 seconds when the person sensor starts seeing someone'
          : 'Needs the person sensor (it is off)', sw(l.flash), tap('ledSet({ flash: !S.led.flash })'))) +
      `<div class="note">Home Assistant shows the ring as the light “LED ring” of the device WF2489T Kiosk. While the tablet starts, the ring shows the start-up colours (green: starting).</div>` };
  },

  ha: () => ({ title: 'Home Assistant', html:
    group('Address', `
      <div class="row col"><div class="field"><input id="url" type="text" inputmode="url" autocapitalize="off" autocomplete="off" spellcheck="false"
          value="${esc(S.url)}" aria-label="Home Assistant address" onfocus="kbFocus(this)" onkeydown="if (event.key === 'Enter') saveUrl()">
        <button class="btn pri" onclick="saveUrl()">Save</button></div>
        <div class="err-line" id="urlerr" hidden></div>
        <div class="sub" style="font-size:16px;color:var(--dim)">Include the dashboard to start on, for example …/lovelace/kitchen. Saving reloads Home Assistant.</div></div>`) +
    group('Page', `
      <div class="row col"><div class="t">Zoom<div class="sub">Larger text and cards for reading from further away</div></div>
        ${seg(S.zoom, [[80, '80 %'], [90, '90 %'], [100, '100 %'], [110, '110 %'], [125, '125 %'], [150, '150 %']], 'setZoom')}</div>
      ${row('Reload the dashboard', 'Loads the page again and goes back to it', `<button class="btn" onclick="call('reload')">${ic('restart')} Reload</button>`)}`) +
    group('Connection', S.mqtt
      ? row('MQTT', `${esc(S.mqtt)} · device ${esc(S.mqtt_id)}${['connected', 'connecting', 'off'].includes(S.mqtt_state) ? '' : `<br>${esc(S.mqtt_state)}`}`,
          S.mqtt_state === 'connected' ? chip('ok', 'Connected') : S.mqtt_state === 'connecting' ? chip('warn', 'Connecting') : chip('err', 'Not connected'))
        + row('Shown in Home Assistant as', 'WF2489T Kiosk: display, brightness, auto brightness, reload, page address, LED ring, ambient light, processor temperature')
      : row('MQTT', 'Not set up (KIOSK_MQTT_URL in /etc/default/kiosk)', chip('', 'MQTT off'))) }),

  net: () => {
    const wired = S.net.filter(n => !n.wifi), wifi = S.net.find(n => n.wifi);
    const speed = n => n.speed ? (n.speed >= 1000 ? `${n.speed / 1000} Gbit/s` : `${n.speed} Mbit/s`) : '–';
    const ethCard = n => {
      const up = n.state === 'up', st = n.ip ? chip('ok', 'Connected') : up ? chip('warn', 'No address') : chip('', 'No cable');
      return `<div class="card"><div class="hero"><div class="tile" style="background:#26a69a22;color:#4db6ac">${ic('eth')}</div>
          <div style="flex:1"><div class="big">${n.ip ? 'Connected' : up ? 'Waiting for an address' : 'No cable'}</div>
          <div class="small">${esc(n.name)}${n.speed ? ' · ' + speed(n) : ''}</div></div>${st}</div>
        <div class="facts"><div><b>IP address</b><span>${esc(noPrefix(n.ip) || '–')}</span></div><div><b>MAC</b><span>${esc(n.mac || '–')}</span></div>
          <div><b>Gateway</b><span>${esc(n.ip && S.gateway || '–')}</span></div><div><b>Speed</b><span>${speed(n)}</span></div></div></div>`;
    };
    return { title: 'Network', html:
      `<div class="gt">Ethernet</div>` + (wired.length ? wired.map(ethCard).join('') : `<div class="card">${empty('eth', 'No Ethernet port found', '')}</div>`) +
      group('Wi-Fi', !wifi ? empty('wifioff', 'No Wi-Fi adapter', 'This tablet works over Ethernet.')
        : wifi.ssid ? `<div class="hero"><div class="tile" style="background:#26a69a22;color:#4db6ac">${ic('net')}</div>
            <div style="flex:1"><div class="big">Connected to ${esc(wifi.ssid)}</div><div class="small">${esc(wifi.name)}${wifi.freq ? ` · ${(wifi.freq / 1000).toFixed(1)} GHz` : ''}</div></div>${sig(wifi.signal)}</div>
            <div class="facts"><div><b>IP address</b><span>${esc(noPrefix(wifi.ip) || '–')}</span></div><div><b>Signal</b><span>${esc(wifi.signal || '–')}</span></div>
              <div><b>MAC</b><span>${esc(wifi.mac || '–')}</span></div><div><b>Region</b><span>${esc(S.wifi_reg || '–')}</span></div></div>`
          : row('Not connected', `${esc(wifi.name)} · no Wi-Fi network in use`, chip('', 'Off'))) +
      `<div class="note">Wi-Fi networks are set up when the tablet is installed, not here.</div>` +
      group('This tablet', row('Hostname', 'Name of the tablet in the network', val(S.host))) };
  },

  zigbee: () => {
    if (!Z) return { title: 'Zigbee', html: group('', row('Loading…', '')) };
    if (!Z.installed) return { title: 'Zigbee', html: `<div class="card">${empty('zigbee', 'Zigbee is not installed on this tablet', '')}</div>` };
    if (Z.status && Z.status.state === 'no_radio')
      return { title: 'Zigbee', html: `<div class="card">${empty('zigbee', 'No Zigbee radio found', 'This tablet has no Zigbee module.')}</div>` };
    const run = zbRunning(), st = Z.status || {};
    let html = group('', row('Zigbee router', zbBusy === 'mode' ? 'Switching…' : 'Extends your Zigbee network (for example Zigbee2MQTT) from this tablet',
      sw(run), zbBusy ? 'class="row off"' : tap('zbToggle()')));
    if (!run) {
      html += `<div class="card">${empty('zigbee', Z.active === 'failed' ? 'The Zigbee router stopped with an error' : 'The Zigbee router is off',
        'Turn it on to use this tablet as a Zigbee router. It stays in its network when you turn it off and on again.')}</div>`;
      return { title: 'Zigbee', html };
    }
    const joined = st.state === 'joined';
    const big = joined ? 'In the network' : st.state === 'not_joined' ? 'Not in a network' : st.state === 'error' ? 'Error' : 'Starting…';
    const ch = joined ? chip('ok', 'Joined') : st.state === 'not_joined' ? chip('warn', 'Not joined') : st.state === 'error' ? chip('err', 'Error') : chip('warn', 'Starting');
    const last = ago(st.last_rx);
    html += group('Status', `<div class="hero"><div class="tile" style="background:#ffb30022;color:#ffca28">${ic('zigbee')}</div>
        <div style="flex:1"><div class="big">${big}</div><div class="small">${st.error ? esc(st.error) : last ? 'Last message ' + last : ''}</div></div>${ch}</div>
      <div class="facts"><div><b>Node</b><span>${esc(hex(st.node_id))}</span></div><div><b>Channel</b><span>${esc(st.channel ?? '–')}</span></div>
        <div><b>PAN</b><span>${esc(hex(st.pan_id))}</span></div><div><b>Neighbors</b><span>${ZN ? ZN.length : ZI ? esc(ZI.neighbor_count) : '–'}</span></div></div>`);
    html += group('Network',
      (joined ? '' : row('Join a network', 'First open “Permit join” in Zigbee2MQTT · takes up to 2 minutes',
        `<button class="btn pri" ${zbBusy ? 'disabled' : ''} onclick="zbJoin()">${zbBusy === 'join' ? 'Joining…' : 'Join'}</button>`)) +
      row('Neighbors', 'Devices this tablet hears, with link quality', chev, tap("go('neigh')")) +
      row('Radio info', 'Firmware, addresses, counters', chev, tap("go('radio')")));
    const lvl = st.tx_power === S.tx_max ? 'max' : st.tx_power === S.tx_normal ? 'normal' : null;
    html += group('Transmit power', `<div class="row col ${zbBusy ? 'off' : ''}"><div class="t">Power
        <div class="sub">Maximum allowed reaches further. The limit follows the country (${esc(countryName(S.country))}, see Region).</div></div>
        ${seg(lvl, [['normal', 'Normal'], ['max', 'Maximum allowed']], 'zbTx')}</div>`);
    if (zbBusy && zbBusy !== 'mode') html += `<div class="note">${zbBusy === 'join' ? 'Joining… (up to 2 minutes)' : zbBusy === 'leave' ? 'Leaving…' : 'Working…'}</div>`;
    if (joined) html += group('', row('<span class="danger">Leave the network</span>', 'Devices that route through this tablet must find another way', chev,
      zbBusy ? 'class="row off"' : tap('askLeave()')));
    return { title: 'Zigbee', html };
  },

  neigh: () => ({ title: 'Neighbors', back: 'zigbee', html: !zbRunning() ? `<div class="card">${empty('zigbee', 'The Zigbee router is off', '')}</div>`
    : ZN == null ? group('', row(zbErr ? esc(zbErr) : 'Loading…', ''))
    : !ZN.length ? `<div class="card">${empty('zigbee', 'No neighbors yet', 'Routers near the tablet show up here a few minutes after it joins.')}</div>`
    : group('Link quality (0–255, higher is better)', [...ZN].sort((a, b) => (b.lqi ?? 0) - (a.lqi ?? 0)).map(n => {
        const l = n.lqi ?? 0, c = l >= 170 ? 'var(--ok)' : l >= 90 ? 'var(--warn)' : 'var(--err)', id = hex(n.node_id);
        return row(`<span class="mono" style="font-size:21px">${esc(id)}</span>${id === '0x0000' ? ' · Coordinator' : ''}`, `<span class="mono" style="font-size:16px">${esc(n.ieee ?? '')}</span>`,
          `<div class="lqi"><div class="bar"><i style="width:${l / 2.55}%;background:${c}"></i></div><span>${esc(l)}</span></div>`);
      }).join('')) + `<div class="note">The router only knows addresses; the device names live in Zigbee2MQTT.</div>` }),

  radio: () => {
    if (!zbRunning()) return { title: 'Radio info', back: 'zigbee', html: `<div class="card">${empty('zigbee', 'The Zigbee router is off', '')}</div>` };
    if (!ZI) return { title: 'Radio info', back: 'zigbee', html: group('', row(zbErr ? esc(zbErr) : 'Loading…', '')) };
    const f = [['Firmware', 'EmberZNet ' + (ZI.emberznet ?? '?')], ['Protocol', 'EZSP ' + (ZI.ezsp_protocol ?? '?')], ['Bootloader', ZI.bootloader ?? '–'],
      ['Port', ZI.port], ['Role', ZI.node_type ?? '–'], ['IEEE address', ZI.ieee], ['Extended PAN', ZI.ext_pan], ['Children', ZI.child_count],
      ['Messages received', ZI.rx_count]];
    const cnt = Object.entries(ZI.counters || {}).filter(([, v]) => v);
    return { title: 'Radio info', back: 'zigbee', html: group('Radio', f.map(([k, v]) => row(k, '', val(v ?? '–'))).join('')) +
      (cnt.length ? group('Counters since the radio started (only those above 0)', cnt.map(([k, v]) => row(esc(k.replace(/_/g, ' ')), '', val(v))).join('')) : '') };
  },

  person: () => {
    const p = S.person, l = p.live, run = p.enabled && l && l.enabled;
    let html = group('', row('Person sensor', 'Turns the screen on when the front camera sees someone · images are never stored or sent',
      sw(p.enabled), tap('personSet({ enabled: !S.person.enabled })')));
    if (!p.enabled) return { title: 'Person sensor', html: html + `<div class="card">${empty('person', 'The person sensor is off',
      'The screen turns on with a touch and off after the time without a touch (Display). The camera is not used.')}</div>` };
    const lvl = sensOf(p.threshold), yes = b => b ? 'Yes' : 'No';
    html += group('Screen', `<div class="row col"><div class="t">Wake on<div class="sub">The screen stays on while someone is seen; off after the time set in Display</div></div>
        ${seg(p.wake, [['room', 'Someone in the room'], ['near', 'Someone near']], 'personWake')}</div>`);
    html += group('Detection', `<div class="row col"><div class="t">Sensitivity<div class="sub">${lvl
        ? 'Higher finds people sooner and further away, but may also react to things that only look like a person'
        : `Custom: threshold ${p.threshold.toFixed(2)} (Advanced)`}</div></div>
        ${seg(lvl, SENS.map(([v, n]) => [v, n]), 'personSens')}</div>
      ${row('Advanced', `Threshold ${p.threshold.toFixed(2)} · near from ${pct(p.near)} of the picture height`, chev, tap("go('personAdv')"))}`);
    html += group('Live', !l ? row('Not running', 'The person sensor service is not running (see journalctl -u wf2489t-person)', chip('err', 'Stopped'))
      : !run ? row('Starting…', 'Opening the camera and the detector', chip('warn', 'Starting'))
      : `<div class="hero"><div class="tile" style="background:#ab47bc22;color:#ce93d8">${ic('person')}</div>
          <div style="flex:1"><div class="big">${l.room ? (l.near ? 'Someone near' : 'Someone in the room') : 'Nobody seen'}</div>
          <div class="small">Check time ${l.check_ms == null ? '–' : l.check_ms + ' ms'} · ${ago(l.updated) || ''}</div></div>
          ${l.room ? chip('ok', 'Person') : chip('', 'Nobody')}</div>
        <div class="facts"><div><b>Person</b><span>${yes(l.room)}</span></div><div><b>Near</b><span>${yes(l.near)}</span></div>
          <div><b>Confidence</b><span>${pct(l.score)}</span></div><div><b>Box size</b><span>${pct(l.box)}</span></div></div>`);
    html += group('About', row('Model', 'Finds people in the camera picture', val('EfficientDet-Lite0 (int8)')) +
      row('Runs on', 'The detector runs on the neural processor (NPU), not on the main processor', val(run ? (l.npu ? 'NPU' : 'NPU not in use') : '–')) +
      row('Checks per second', 'Twice as often for 10 s after someone was seen', val(run ? l.rate.toFixed(1) : '–')));
    return { title: 'Person sensor', html };
  },

  personAdv: () => {
    const p = S.person, l = p.live, run = p.enabled && l && l.enabled, [t0, t1] = p.threshold_range, [n0, n1] = p.near_range;
    const slider = (id, lo, hi, v, label, fn) => `<div class="slider"><input id="${id}" type="range" min="${Math.round(lo * 100)}" max="${Math.round(hi * 100)}" value="${Math.round(v * 100)}"
      style="--p:${(v - lo) / (hi - lo) * 100}%" oninput="advMove(this, ${lo}, ${hi}, '${fn}')" onchange="advDone(this, '${id}')" aria-label="${label}"><span class="bv" id="${id}v">${fn === 'thr' ? v.toFixed(2) : pct(v)}</span></div>`;
    return { title: 'Advanced', back: 'person', html:
      group('Person', `<div class="row col ${p.enabled ? '' : 'off'}"><div class="t">Threshold<div class="sub">Lowest confidence that counts as a person (Low ${SENS[0][2]}, Medium ${SENS[1][2]}, High ${SENS[2][2]})</div></div>
        ${slider('thr', t0, t1, p.threshold, 'Threshold', 'thr')}</div>
        <div class="row col ${p.enabled ? '' : 'off'}"><div class="t">Near<div class="sub">A person counts as near from this height of the box, as a share of the picture height</div></div>
        ${slider('near', n0, n1, p.near, 'Near', 'near')}</div>`) +
      group('Now', run ? row('Best detection', 'Compare while standing where it should react', val(`${pct(l.score)} · box ${pct(l.box)}`))
        : row('Not running', p.enabled ? 'The person sensor service is not running' : 'The person sensor is off', '')) };
  },

  security: () => ({ title: 'Security', html:
    group('Settings PIN', row('PIN', S.pin ? 'Asked each time the settings open' : 'Anyone can open the settings', chip(S.pin ? 'ok' : '', S.pin ? 'On' : 'Off')) +
      row(S.pin ? 'Change PIN' : 'Set a PIN', '4 digits', chev, tap("go('pin')")) +
      (S.pin ? row('<span class="danger">Remove PIN</span>', '', chev, tap('askRemovePin()')) : '')) }),

  pin: () => ({ title: S.pin ? 'Change PIN' : 'Set a PIN', back: 'security', html:
    `<div class="card"><div class="inline-pad"><div class="why" id="pinwhy" style="font-size:22px">Enter a new PIN</div>${keypad('new')}</div></div>` }),

  region: () => {
    const wifi = S.net.find(n => n.wifi), want = S.country;
    return { title: 'Region', desc: 'The country sets the legal radio limits for Zigbee and Wi-Fi.', html:
      group('Country', COUNTRIES.map(([c, n]) => row(n, c === '00' ? 'Uses the EU limits (safe everywhere in Europe)' : '',
        want === c ? ic('check', 'color:var(--primary);width:30px;height:30px') : '', tap(`setCountry('${c}')`))).join('')) +
      group('What it changes',
        row('Zigbee transmit power', 'Normal and Maximum allowed follow the limit of this country', '') +
        (wifi ? row('Wi-Fi region', S.wifi_reg && S.wifi_reg !== want
            ? `Now ${esc(S.wifi_reg)}; changes to ${esc(want)} at the next app start (System, Restart the app)` : 'Allowed Wi-Fi channels and power', val(S.wifi_reg || '–'))
          : row('Wi-Fi region', 'No Wi-Fi adapter on this tablet', ''))) };
  },

  system: () => ({ title: 'System', html:
    `<div class="tiles">
      <div class="card"><b>Temperature</b><span>${S.temp.toFixed(0)} °C</span><small>processor${S.temp >= 80 ? ', hot' : ''}</small></div>
      <div class="card"><b>Running for</b><span>${uptime(S.uptime_h)}</span><small>since the last start</small></div>
      <div class="card"><b>Updates</b><span>${UP ? UP.count : '…'}</span><small>${UP ? UP.count ? 'available · install over SSH with apt upgrade' : 'everything is up to date' : 'checking…'}</small></div></div>` +
    group('', row('About this tablet', 'Version, device, licences', chev, tap("go('about')")) +
      (UP && UP.count ? row('Updates available', esc(UP.packages.slice(0, 4).map(p => p.name).join(', ')) + (UP.count > 4 ? ', …' : ''), chev, tap("go('updates')")) : '')) +
    group('Restart',
      row('Restart the app', 'Takes about 5 seconds; the screen goes black briefly', `<button class="btn" onclick="askRestart()">${ic('restart')} Restart</button>`) +
      row('Reboot the tablet', 'Takes about a minute', `<button class="btn red" onclick="askReboot()">${ic('power')} Reboot</button>`)) }),

  about: () => ({ title: 'About', back: 'system', html:
    group('Software', [['App version', S.version], ['U-Boot', S.uboot], ['Linux', S.kernel], ['Debian', S.debian]].map(([k, v]) => row(k, '', val(v || '–'))).join('')) +
    group('Device', [['Model', 'WF2489T'], ['Chip serial number', S.serial || '–'], ['Hostname', S.host], ['Home Assistant device id', S.mqtt_id],
      ['Memory', `${gb(S.mem[0])} of ${gb(S.mem[1])} used`], ['Storage', `${gb(S.disk[0])} of ${gb(S.disk[1])} used`]].map(([k, v]) => row(k, '', val(v))).join('')) +
    group('', row('Licences', 'Open-source software used on this tablet', chev, tap("go('lic')"))) }),

  lic: () => ({ title: 'Licences', back: 'about', html:
    group('', [['wf2489t-kiosk (this app)', 'MIT'], ['Tauri, wry, tao', 'MIT or Apache-2.0'], ['WebKitGTK', 'LGPL-2.1 and BSD'], ['GTK 3', 'LGPL-2.1'],
      ['rumqttc', 'Apache-2.0'], ['Linux kernel', 'GPL-2.0'], ['Debian packages', 'see /usr/share/doc/<package>/copyright']].map(([k, v]) => row(k, esc(v))).join('')) }),

  updates: () => ({ title: 'Updates available', back: 'system', html: !UP ? group('', row('Checking…', '')) :
    group(UP.checked ? `Package lists from ${new Date(UP.checked * 1000).toLocaleString()}` : '',
      UP.packages.length ? UP.packages.map(p => row(esc(p.name), `${esc(p.from)} → ${esc(p.to)}`)).join('') : row('Everything is up to date', '')) +
    `<div class="note">Installing is not offered here: run <span class="mono">apt upgrade</span> over SSH.</div>` }),
};

// ---------- drawing ----------
function catOf(page, a) { let c = page; while (!CATS.some(k => k.id === c)) c = PAGES[c](a).back; return c; }
function go(page, a = null) {
  if (!S) return;
  cur = page; arg = a; topCat = catOf(page, a); lastHtml = '';
  $('scroll').scrollTop = 0;
  render(true);
  if (['zigbee', 'neigh', 'radio'].includes(page)) zbDetails();
  if (page === 'system' || page === 'updates') loadUpdates();
}
function goBack() { const p = PAGES[cur](arg); if (p.back) go(p.back); }
const canRender = () => !dragging && Date.now() > touchUntil && cur !== 'pin' &&
  !(document.activeElement && document.activeElement.tagName === 'INPUT' && document.activeElement.type === 'text');
function render(force) {
  if (!S) return;
  $('cats').innerHTML = CATS.map(c => `<button class="cat ${c.id === topCat ? 'sel' : ''}" onclick="go('${c.id}')">
    <span class="tile" style="background:${c.hue}26;color:${c.hue}">${ic(c.icon)}</span>
    <span class="t"><div class="n">${c.name}</div><div class="s">${c.sum()}</div></span></button>`).join('');
  if (!force && !canRender()) return;
  const p = PAGES[cur](arg);
  if (!force && p.html === lastHtml) return;
  lastHtml = p.html;
  $('ptitle').textContent = p.title;
  $('pdesc').textContent = p.desc || '';
  $('pdesc').hidden = !p.desc;
  $('crumb').hidden = !p.back;
  if (p.back) $('crumb').querySelector('span').textContent = PAGES[p.back](arg).title;
  $('content').innerHTML = p.html;
}
// no redraw while a finger is down (a redraw under the finger would lose the tap)
// a finger is down: don't redraw under it; at most 3 s, in case the release is never reported
document.addEventListener('pointerdown', () => { touchUntil = Date.now() + 3000; }, true);
const lift = () => { touchUntil = Date.now() + 400; };
document.addEventListener('pointerup', lift, true);
document.addEventListener('pointercancel', lift, true);

// ---------- toast and dialogs ----------
let toastT = null;
function toast(t, bad) {
  const e = $('toast'); e.textContent = t; e.className = bad ? 'bad' : ''; e.hidden = false;
  clearTimeout(toastT); if (!bad) toastT = setTimeout(() => { e.hidden = true; }, 3500);
}
const fail = e => toast(String(e), true);
let dlgFn = null;
function confirmDlg(title, text, action, fn) {
  dlgFn = fn;
  $('overlay').innerHTML = `<div class="scrim" onclick="if (event.target === this) closeDlg()"><div class="dialog" role="dialog" aria-modal="true">
    <h2>${title}</h2><p>${text}</p><div class="btns"><button class="btn" onclick="closeDlg()">Cancel</button>
    <button class="btn red" onclick="const f = dlgFn; closeDlg(); f()">${action}</button></div></div></div>`;
}
function closeDlg() { $('overlay').innerHTML = ''; dlgFn = null; }

// ---------- actions ----------
function bright(el) {
  dragging = true;
  el.style.setProperty('--p', el.value + '%'); $('bv').textContent = el.value + ' %';
  S.brightness = +el.value; S.auto = false;
  call('set_brightness', { percent: +el.value, save: false }).catch(fail);
}
function brightDone(el) { dragging = false; call('set_brightness', { percent: +el.value, save: true }).catch(fail); }
function setAuto() { S.auto = !S.auto; render(true); call('set_auto', { on: S.auto }).catch(fail); }
function setTimeoutMin(m) { S.timeout = m; render(true); call('set_timeout', { minutes: m }).catch(fail); }
function setZoom(p) { S.zoom = p; render(true); call('set_zoom', { percent: p }).catch(fail); }
// LED ring
function ledSet(o, save = true) {
  Object.assign(S.led, o);
  if (save) render(true);
  call('set_led', { ...o, save }).catch(fail);
}
function ledHue(el) {
  dragging = true;
  const c = hueRgb(+el.value);
  S.led.on = true; S.led.rgb = c;
  const pv = $('ledprev'); if (pv) pv.style.background = rgbCss(c);
  document.querySelectorAll('.swatch.on').forEach(e => e.classList.remove('on'));
  call('set_led', { on: true, rgb: c, save: false }).catch(fail);
}
function ledHueDone(el) { dragging = false; ledSet({ on: true, rgb: hueRgb(+el.value) }); }
function ledBright(el) {
  dragging = true;
  el.style.setProperty('--p', el.value + '%'); $('ledbv').textContent = el.value + ' %';
  const b = Math.max(1, Math.round(el.value * 2.55));
  S.led.on = true; S.led.brightness = b;
  call('set_led', { on: true, brightness: b, save: false }).catch(fail);
}
function ledBrightDone(el) { dragging = false; ledSet({ on: true, brightness: Math.max(1, Math.round(el.value * 2.55)) }); }
// person sensor
async function personSet(o) {
  Object.assign(S.person, o); render(true);
  try { S.person = await call('set_person', o); } catch (e) { fail(e); }
  render(true);
}
const personWake = w => personSet({ wake: w });
const personSens = v => personSet({ threshold: SENS.find(x => x[0] === v)[2] });
function advMove(el, lo, hi, kind) {
  dragging = true;
  const v = el.value / 100;
  el.style.setProperty('--p', (v - lo) / (hi - lo) * 100 + '%');
  $(el.id + 'v').textContent = kind === 'thr' ? v.toFixed(2) : pct(v);
}
function advDone(el, id) { dragging = false; personSet(id === 'thr' ? { threshold: el.value / 100 } : { near: el.value / 100 }); }
async function saveUrl() {
  const f = $('url'), e = $('urlerr');
  try { e.hidden = true; await call('set_url', { url: f.value }); f.blur(); }  // closes the settings
  catch (err) { e.textContent = String(err); e.hidden = false; }
}
async function setCountry(c) {
  S.country = c; render(true);
  try { await call('set_country', { code: c }); toast('Country: ' + countryName(c)); } catch (e) { fail(e); }
  refresh(); zbPoll();
}
function askRemovePin() {
  confirmDlg('Remove the PIN?', 'Anyone at the tablet can then open the settings.', 'Remove', async () => {
    try { await call('set_pin', { pin: '' }); S.pin = false; render(true); toast('PIN removed'); } catch (e) { fail(e); }
  });
}
function askRestart() { confirmDlg('Restart the app?', 'The screen goes black for a few seconds, then Home Assistant opens again.', 'Restart', () => call('restart_app').catch(fail)); }
function askReboot() {
  confirmDlg('Reboot the tablet?', 'The tablet is gone for about a minute, also in Home Assistant.', 'Reboot', async () => {
    try { await call('reboot'); toast('Rebooting…'); } catch (e) { fail(e); }
  });
}

// Zigbee
async function zbPoll() {
  try { Z = await call('zigbee_status'); } catch (e) { Z = { installed: true, active: 'failed', status: { error: String(e) } }; }
  render();
}
async function zbDetails() {
  if (!zbRunning() || !['zigbee', 'neigh', 'radio'].includes(cur)) return;
  try {
    const [i, n] = [await call('zigbee_cmd', { cmd: 'info', args: {} }), await call('zigbee_cmd', { cmd: 'neighbors', args: {} })];
    ZI = i.ok === false ? ZI : i;
    ZN = n.ok === false ? ZN : (Array.isArray(n) ? n : n.neighbors || []);
    zbErr = i.ok === false ? i.error : n.ok === false ? n.error : '';
  } catch (e) { zbErr = String(e); }
  render();
}
async function zbToggle() {
  const on = !zbRunning(); zbBusy = 'mode'; render(true);
  try { await call('zigbee_mode', { router: on }); toast(on ? 'Zigbee router started' : 'Zigbee router stopped'); } catch (e) { fail(e); }
  zbBusy = ''; ZI = ZN = null; await zbPoll(); render(true); zbDetails();
}
async function zbRun(kind, cmd) {
  zbBusy = kind; render(true);
  try { const r = await call('zigbee_cmd', { cmd, args: {} }); if (r.ok === false) fail(r.error); else toast(kind === 'join' ? `Joined the network on channel ${r.channel ?? '?'}` : 'Left the network'); }
  catch (e) { fail(e); }
  zbBusy = ''; await zbPoll(); render(true); zbDetails();
}
const zbJoin = () => zbRun('join', 'join');
function askLeave() {
  confirmDlg('Leave the Zigbee network?', 'Devices that talk through this tablet have to find another route. To come back, open permit-join in Zigbee2MQTT and tap Join.',
    'Leave', () => zbRun('leave', 'leave'));
}
async function zbTx(level) {
  zbBusy = 'tx'; render(true);
  try { const r = await call('zigbee_tx', { max: level === 'max' }); if (r && r.ok === false) fail(r.error); } catch (e) { fail(e); }
  zbBusy = ''; await zbPoll(); render(true);
}

async function loadUpdates() {
  try { UP = await call('updates'); } catch (e) { UP = null; }
  render();
}

// ---------- PIN keypad (unlock and change; no on-screen keyboard needed) ----------
let pinBuf = '', pinMode = '', pinFirst = '';
function keypad(mode) {
  pinMode = mode; pinBuf = ''; pinFirst = '';
  const k = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(n => `<button onclick="pk('${n}')">${n}</button>`).join('');
  return `<div class="dots" id="dots">${'<i></i>'.repeat(4)}</div><div class="pad">${k}
    <button class="txt" onclick="${mode === 'unlock' ? 'closeSettings()' : "go('security')"}">Cancel</button><button onclick="pk('0')">0</button>
    <button class="txt" onclick="pk('del')">Delete</button></div>`;
}
function dots() { document.querySelectorAll('#dots i').forEach((e, i) => e.classList.toggle('f', i < pinBuf.length)); }
function wrong(msg) {
  const d = $('dots'); d.classList.remove('shake'); void d.offsetWidth; d.classList.add('shake');
  $('pinwhy').textContent = msg; pinBuf = ''; dots();
}
function pk(d) {
  pinBuf = d === 'del' ? pinBuf.slice(0, -1) : (pinBuf + d).slice(0, 4);
  dots();
  if (pinBuf.length < 4) return;
  const pin = pinBuf;
  setTimeout(async () => {
    if (pinMode === 'unlock') {
      if (await call('check_pin', { pin })) $('lockov').innerHTML = '';
      else wrong('Wrong PIN');
    } else if (!pinFirst) { pinFirst = pin; pinBuf = ''; dots(); $('pinwhy').textContent = 'Enter it again'; }
    else if (pinFirst !== pin) { pinFirst = ''; wrong('The two PINs were different. Enter a new PIN.'); }
    else {
      try { await call('set_pin', { pin }); S.pin = true; toast('PIN set'); go('security'); } catch (e) { fail(e); go('security'); }
    }
  }, 120);
}
function lock() {
  $('lockov').innerHTML = `<div class="lock"><h2>Enter PIN</h2><div class="why" id="pinwhy">to open the tablet settings</div>${keypad('unlock')}</div>`;
}

// ---------- on-screen keyboard ----------
// squeekboard shrinks the window: keep the focused field in view
function kbFocus(el) { setTimeout(() => el.scrollIntoView({ block: 'center' }), 350); }
window.addEventListener('resize', () => {
  const a = document.activeElement;
  if (a && a.tagName === 'INPUT') setTimeout(() => a.scrollIntoView({ block: 'center' }), 100);
});

// ---------- open / close ----------
async function refresh() {
  try { S = await call('get_state'); } catch (e) { return; }
  // live value in place, even while a redraw is held back
  const l = $('luxv'); if (l && S.lux != null) l.textContent = S.lux.toFixed(S.lux < 10 ? 1 : 0);
  render();
}
function stopTimers() { timers.forEach(clearInterval); timers = []; }
function closeSettings() {
  stopTimers(); closeDlg(); $('lockov').innerHTML = '';
  if (document.activeElement) document.activeElement.blur();
  call('close_settings');
}
// called by the app each time the settings window is shown
window.onOpen = async function () {
  stopTimers(); closeDlg();
  await refresh();
  if (!S) return;
  if (cur === 'pin') cur = 'security';
  render(true);
  if (S.pin) lock(); else $('lockov').innerHTML = '';
  zbPoll().then(zbDetails); loadUpdates();
  timers = [setInterval(refresh, 1000), setInterval(zbPoll, 5000), setInterval(zbDetails, 10000)];
};
window.onOpen();
