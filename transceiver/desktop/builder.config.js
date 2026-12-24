'use strict';
// How electron-builder packs the app (package.sh runs it, for each system and processor on its own).
const fs = require('node:fs');
const path = require('node:path');

// The server is "hl2trx" too: on Linux it lives in /opt/hl2trx and its command is hl2trx, so the app's are
// hl2trx-client there. In the menus it's "hl2trx client" on every system.
const linux = process.env.DESKTOP_FOR === 'linux';

const after = path.join(__dirname, 'dist', 'after-install.sh');
if (linux) {
  fs.mkdirSync(path.dirname(after), { recursive: true });
  fs.writeFileSync(after, fs.readFileSync(path.join(__dirname, 'node_modules/app-builder-lib/templates/linux/after-install.tpl'), 'utf8') + fs.readFileSync(path.join(__dirname, 'linux/after-install.sh'), 'utf8'));
}

module.exports = {
  appId: 'com.hl2trx.client',
  productName: linux ? 'hl2trx-client' : 'hl2trx client',
  copyright: 'Copyright © 2026 madpsy',
  directories: { output: 'dist', buildResources: 'assets' },
  files: ['main.js', '*-preload.js', 'lib/**', 'pages/**', 'assets/icon.svg', 'assets/icon.png', 'package.json', '!node_modules/koffi/{vendor,lib,doc}/**', '!node_modules/koffi/src/**/*.{c,cc,h,hh,cpp,inc,asm,S,txt}', '!**/*.{md,d.ts,map}'],
  npmRebuild: false,
  electronLanguages: ['en', 'en-GB', 'en-US'],
  publish: null,
  // (nothing but this app is run by its program, whatever it's started with)
  electronFuses: {
    runAsNode: false,
    enableNodeOptionsEnvironmentVariable: false,
    enableNodeCliInspectArguments: false,
    enableCookieEncryption: true,
    enableEmbeddedAsarIntegrityValidation: true,
    onlyLoadAppFromAsar: true,
  },
  mac: {
    category: 'public.app-category.utilities',
    icon: 'assets/icon-mac.png',
    target: 'dmg',
    hardenedRuntime: true,
    gatekeeperAssess: false,
    entitlements: 'mac/entitlements.plist',
    entitlementsInherit: 'mac/entitlements.plist',
    notarize: !!process.env.APPLE_ID,
    extendInfo: {
      NSMicrophoneUsageDescription: 'To transmit your voice.',
      NSLocalNetworkUsageDescription: 'To find and use the hl2trx servers on your network.',
      NSBonjourServices: ['_hl2trx._tcp'],
    },
  },
  dmg: { title: process.env.CLIENT_DISK || 'hl2trx client' },
  win: { icon: 'assets/icon.png', target: 'nsis' },
  nsis: { include: 'windows/installer.nsh', oneClick: true, perMachine: false, shortcutName: 'hl2trx client', uninstallDisplayName: 'hl2trx client' },
  linux: {
    icon: 'assets/icon.png',
    executableName: 'hl2trx-client',
    category: 'Network;HamRadio',
    maintainer: 'madpsy <madpsy@users.noreply.github.com>',
    synopsis: 'hl2trx, the Hermes-Lite 2 transceiver, in a window of its own',
    description: 'Opens the pages of an hl2trx server: those on the network are found, or any address given.',
    target: ['AppImage', 'deb'],
    extraResources: [{ from: 'linux/70-hl2trx-client.rules', to: '70-hl2trx-client.rules' }],
    desktop: { entry: { Name: 'hl2trx client', Comment: 'Transceiver for the Hermes-Lite 2', Keywords: 'radio;sdr;ham;', StartupWMClass: 'hl2trx-client' } },
  },
  deb: {
    packageName: 'hl2trx-client',
    // (Ubuntu 24.04 gives another package, OSS's, for plain libasound2: the one with ALSA in it first)
    depends: ['libgtk-3-0', 'libnotify4', 'libnss3', 'libxss1', 'libxtst6', 'xdg-utils', 'libatspi2.0-0', 'libuuid1', 'libsecret-1-0', 'libasound2t64 | libasound2', 'libgbm1', 'libx11-6'],
    afterInstall: 'dist/after-install.sh',
    fpm: ['linux/70-hl2trx-client.rules=/usr/lib/udev/rules.d/70-hl2trx-client.rules'],
  },
};
