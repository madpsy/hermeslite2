// Installing the page as an app (its own window and icon): the steps for each kind of device, and trusting
// the server's certificate authority there first. A browser installs only a page whose certificate it
// trusts (going on past its warning isn't enough), and the server's own is trusted by nobody until its authority
// (/ca.crt) is put on the device.

export type Device = 'android' | 'ios' | 'windows' | 'mac' | 'linux';

export const DEVICES: { id: Device; name: string }[] = [
  { id: 'android', name: 'Android' },
  { id: 'ios', name: 'iPhone, iPad' },
  { id: 'windows', name: 'Windows' },
  { id: 'mac', name: 'Mac' },
  { id: 'linux', name: 'Linux' },
];

/** The device a browser says it's on (an iPad says it's a Mac, but one with a touch screen). */
export function deviceOf(agent: string, touchPoints = 0): Device {
  if (/android/i.test(agent)) return 'android';
  if (/iphone|ipad|ipod/i.test(agent)) return 'ios';
  if (/macintosh|mac os x/i.test(agent)) return touchPoints > 1 ? 'ios' : 'mac';
  if (/windows/i.test(agent)) return 'windows';
  return 'linux';
}

/** What the authority's file is called once downloaded. */
export const CA_FILE = 'hl2trx-ca.crt';

/** Trusting the authority, once its file is downloaded. */
export const TRUST: Record<Device, string[]> = {
  android: [
    'Open the phone’s Settings, search for “CA certificate” and choose it (it’s usually under Security, Encryption & credentials, Install a certificate).',
    `Accept the warning, then choose the file you downloaded, ${CA_FILE}.`,
    'Close Chrome completely and open this page again: its “Not secure” warning has gone.',
  ],
  ios: [
    'Do this in Safari: it asks whether to download a configuration profile. Allow it.',
    'Open Settings, tap Profile Downloaded near the top (or General, VPN & Device Management), then Install.',
    'In Settings, General, About, Certificate Trust Settings, switch on the one named “hl2trx on …”.',
    'Open this page again.',
  ],
  windows: [
    `Open the file you downloaded, ${CA_FILE}, and choose Install Certificate, then Current User.`,
    'Choose “Place all certificates in the following store”, Browse, Trusted Root Certification Authorities, then finish and answer Yes.',
    'Close every window of the browser and open this page again: its “Not secure” warning has gone.',
  ],
  mac: [
    `Open the file you downloaded, ${CA_FILE}: Keychain Access adds it (to the login keychain).`,
    'In Keychain Access, double-click the one named “hl2trx on …”, open Trust and set “When using this certificate” to Always Trust.',
    'Quit the browser and open this page again: its warning has gone.',
  ],
  linux: [
    'In Chrome, open chrome://certificate-manager, then Custom, Installed by you.',
    `Beside Trusted certificates, choose Import, and the file you downloaded, ${CA_FILE}.`,
    'Close every window of the browser and open this page again: its “Not secure” warning has gone.',
  ],
};

/** Installing the page, once the browser trusts it. */
export const INSTALL: Record<Device, string[]> = {
  android: ['In Chrome, open the ⋮ menu and choose Add to home screen, then Install.'],
  ios: ['In Safari, tap Share, then Add to Home Screen.'],
  windows: ['In Chrome or Edge, click the install icon at the right of the address bar (or, in the browser’s menu, Install page as app).'],
  mac: ['In Chrome or Edge, click the install icon at the right of the address bar. In Safari, choose File, then Add to Dock.'],
  linux: ['In Chrome, click the install icon at the right of the address bar (or, in the ⋮ menu, Install page as app).'],
};
