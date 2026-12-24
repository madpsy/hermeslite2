'use strict';
const choose = (id) => void window.app.ask('pick:choose', id);
function draw(list) {
  document.getElementById('say').textContent = list.length ? 'Choose the controller for hl2trx to use. It’s asked once: after that it’s used whenever it’s plugged in.' : 'None found. Plug one in: it appears here.';
  document.getElementById('list').replaceChildren(
    ...list.map((d) => {
      const li = document.createElement('li');
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = d.name;
      if (d.serial) b.append(Object.assign(document.createElement('span'), { textContent: `serial ${d.serial}` }));
      b.addEventListener('click', () => choose(d.id));
      li.append(b);
      return li;
    }),
  );
}
document.getElementById('none').addEventListener('click', () => choose(null));
window.addEventListener('keydown', (e) => e.key === 'Escape' && choose(null));
window.app.on('pick:list', draw);
void window.app.ask('pick:list').then(draw);
