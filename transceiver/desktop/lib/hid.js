'use strict';
// The USB controllers the page may use (WebHID), and no others: those it has code for (web/src/engine/controllers.ts,
// ecoder.ts, rc28.ts, tm2.ts). The operator still picks each one, once. `product` null: any of that maker's.
const DEVICES = [
  { vendor: 0x0b33, product: null, name: 'Contour Shuttle' },
  { vendor: 0x077d, product: 0x0410, name: 'Griffin PowerMate' },
  { vendor: 0x1fc9, product: 0x0003, name: 'Expert Electronics E-Coder' },
  { vendor: 0x0c26, product: 0x001e, name: 'Icom RC-28' },
  { vendor: 0x1721, product: 0x0614, name: 'ELAD TM-2' },
];

const known = (d) => DEVICES.find((k) => k.vendor === d?.vendorId && (k.product === null || k.product === d.productId)) ?? null;
const allowed = (d) => known(d) !== null;

/** Devices as the picker lists them. */
const rows = (list) => (list ?? []).filter(allowed).map((d) => ({ id: String(d.deviceId), name: String(d.name || known(d).name).slice(0, 80), serial: String(d.serialNumber || '').slice(0, 60) }));

module.exports = { DEVICES, allowed, rows };
