'use strict';
const it = navigator.language.startsWith('it');
document.documentElement.lang = it ? 'it' : 'en';
const t = (en, italian) => it ? italian : en;
const by = id => document.getElementById(id);
const main = document.querySelector('main');
const statusLine = by('status');
const welcome = t('Scan the QR code in Lumen on your computer.', 'Scansiona il QR di Lumen sul computer.');
const confirmCode = t('Confirm this code on your computer', 'Conferma questo codice sul computer');
const invitation = location.hash.slice(1);
history.replaceState(null, '', '/');
let key = sessionStorage.getItem('device');
let generation = 0;
const visible = text => text.replace(/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, '�');
let chat = '', last = '', busy = false, previous = '', timer, code = '';
function label(id, value) { by(id).textContent = value; }
label('create',t('New task','Nuovo task'));
label('send',t('Send','Invia'));
label('stop',t('Stop','Ferma'));
label('resume',t('Resume','Riprendi'));
label('leave',t('Disconnect','Disconnetti'));
by('prompt').placeholder = t('Message · Read only','Messaggio · Sola lettura');
by('prompt').setAttribute('aria-label',by('prompt').placeholder);
by('chats').setAttribute('aria-label',t('Chats','Conversazioni'));
function clear() {
  generation++;
  key = null;
  sessionStorage.removeItem('device');
  main.hidden = by('leave').hidden = true;
  by('thread').replaceChildren();
  by('requests').replaceChildren();
  by('chats').replaceChildren();
  by('prompt').value = '';
  label('project','');
  statusLine.textContent = welcome;
  clearTimeout(timer);
}
by('leave').onclick = clear;
async function post(path, body) {
  const headers = { 'Content-Type': 'application/json', 'X-Lumen-Id': crypto.randomUUID().replaceAll('-', '') };
  if (key && path === '/api') headers.Authorization = 'Bearer ' + key;
  const response = await fetch(path, { method:'POST', headers, body:JSON.stringify(body), cache:'no-store', credentials:'omit', redirect:'error' });
  if (!response.ok) throw response.status;
  return response.json();
}
function render(data) {
  const text = JSON.stringify(data);
  if (previous === text) return;
  previous = text;
  const thread = by('thread');
  const nearEnd = innerHeight + scrollY > document.documentElement.scrollHeight - 100;
  thread.replaceChildren();
  for (const m of data.messages) {
    const row = document.createElement('article');
    row.className = m.role === 'user' ? 'user' : 'assistant';
    row.textContent = m.text;
    thread.append(row);
  }
  last = data.messages.at(-1)?.id;
  const running = ['running','waiting','queued'].includes(data.status);
  by('stop').hidden = !running;
  by('resume').hidden = data.status !== 'interrupted';
  by('send').disabled = running || !chat;
  by('requests').replaceChildren();
  for (const item of data.requests) {
    const details = document.createElement('pre');
    details.textContent = visible(JSON.stringify(item,null,2));
    by('requests').append(details);
    for (const approve of [false,true]) {
      if (approve && !item.canApprove) continue;
      const button = document.createElement('button');
      button.textContent = approve ? t('Approve once','Approva una volta') : t('Reject','Rifiuta');
      button.onclick = () => {
        if (approve && !confirm(t('Approve once?','Approvare una volta?') + '\n' + item.command + '\n' + visible(item.cwd))) return;
        act({op:'decide',chat,request:item.id,approve});
      };
      by('requests').append(button);
    }
    if (!item.canApprove) by('requests').append(document.createTextNode(t('Approve on desktop only','Approva solo dal desktop')));
  }
  if (nearEnd && !data.requests.length) window.scrollTo(0,document.documentElement.scrollHeight);
}
function choose(id) {
  if (id === chat) return;
  chat = id;
  previous = '';
  by('prompt').value = '';
  render({messages:[],requests:[],status:'idle'});
}
async function refresh() {
  const current = ++generation;
  clearTimeout(timer);
  if (!key || busy) return;
  try {
    const list = await post('/api',{op:'list'});
    if (!key || busy || current !== generation) return;
    main.hidden = by('leave').hidden = false;
    label('project',list.project);
    const select = by('chats');
    if (!list.chats.some(c => c.id === chat)) choose(list.chats[0]?.id || '');
    select.replaceChildren(...list.chats.map(c => new Option(c.title,c.id,false,c.id === chat)));
    const id = chat;
    const data = id && await post('/api',{op:'read',chat:id});
    if (current !== generation || busy || !key || id !== chat) return;
    if (data) render(data);
    by('send').disabled = !chat || ['running','waiting','queued'].includes(data?.status);
    if (!statusLine.dataset.error) statusLine.textContent = '';
  } catch (e) {
    if (current !== generation) return;
    if (e === 401 || e === 403) return clear();
    statusLine.textContent = e === 429 ? t('Too many requests. Waiting…','Troppe richieste. Attendi…')
      : e === 409 ? t('Chat unavailable. Check your computer.', 'Chat non disponibile. Controlla il computer.')
      : e === 423 ? confirmCode + ' · ' + code : t('Disconnected. Reconnecting…','Disconnesso. Riconnessione…');
    main.hidden = true;
  } finally { if (current === generation && key && !busy) timer = setTimeout(refresh,2500); }
}
async function act(action) {
  if (!key || busy) return;
  generation++;
  busy = true;
  clearTimeout(timer);
  delete statusLine.dataset.error;
  main.inert = true;
  try {
    const result = await post('/api',action);
    if (!key) return;
    if (result.id) choose(result.id);
    if (action.op === 'send') by('prompt').value = '';
  } catch {
    statusLine.dataset.error = '1';
    statusLine.textContent = t('Check the result on your computer before retrying.', 'Verifica l’esito sul computer prima di riprovare.');
  } finally {
    busy = false;
    main.inert = false;
    refresh();
  }
}
by('chats').onchange = e => { choose(e.target.value); refresh(); };
by('create').onclick = () => act({op:'new'});
by('send').onclick = () => { const text = by('prompt').value.trim(); if (text && chat) act({op:'send',chat,text}); };
by('stop').onclick = () => act({op:'stop',chat});
by('resume').onclick = () => act({op:'resume',chat,last});
async function start() {
  if (invitation) {
    clear();
    try {
      const pair = await post('/pair',invitation);
      key = pair.key;
      code = pair.code;
      sessionStorage.setItem('device',key);
    } catch (e) { statusLine.textContent = e !== 403 ? t('Cannot connect.', 'Connessione non riuscita.') : t('Invalid or expired QR code.', 'QR non valido o scaduto.'); return; }
  }
  if (key) refresh(); else clear();
}
start();
