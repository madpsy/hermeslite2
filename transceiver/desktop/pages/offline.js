'use strict';
const q = new URLSearchParams(location.search);
document.title = q.get('name') ?? 'hl2trx';
document.getElementById('name').textContent = q.get('name') ?? '';
document.getElementById('why').textContent = q.get('why') ?? '';
document.getElementById('host').textContent = `Trying ${q.get('host') ?? 'it'} again every few seconds. Servers… in the File menu has the others.`;
