# hl2trx client: the desktop app

The pages of an [hl2trx](../README.md) server in windows of their own, on macOS (13 or later), Windows (10 or later)
and Linux. The server does the work, as with a browser: this is only the client. The pages come from the server, so
they're always the version it runs, and nothing here needs updating when the server is.

What it adds to a browser:

- **Finds the servers** on your network, all of them, and remembers those you've used. Or type an address: a name, an
  IP address, or an internet link's `https://` address.
- **No certificate to install:** it shows the server's fingerprint once and asks whether it's yours. From then on it
  accepts that server's own certificate and no other's, and warns you if something else answers in its place.
- **Remembers the password**, encrypted by the system (the macOS keychain, Windows' DPAPI, the Linux desktop's keyring),
  and signs back in when the server restarts. A password the server no longer takes is dropped and asked for again.
- **A push-to-talk key that works from any program** (Settings): held, or pressed once and again.
- **Several windows** (File, New Window), on one server or many, each where you left it. For SO2R, open the server twice
  and choose a session in each: the push-to-talk key goes to the radio that has the TX focus.
- **Sound at once**, with no button to click first, and at full speed behind other windows. The computer is kept from
  sleeping while a server is open (Settings).
- **No repeated questions** for the microphone, MIDI, notifications or controllers.
- Tells you when there's a newer version of itself (Settings turns that off).

## Install

From the [latest release](https://github.com/madpsy/hermeslite2/releases/latest):

| | |
|---|---|
| macOS, Apple silicon | `hl2trx-client-macos-arm64.dmg`: open it and drag the app to Applications |
| macOS, Intel | `hl2trx-client-macos-x86_64.dmg`. It also runs on Apple silicon, but slowly: the app then says so |
| Windows | `hl2trx-client-windows-x86_64.exe`: installs for you alone, and starts. It isn't signed, so Windows may say it protected your PC: More info, Run anyway |
| Debian, Ubuntu, Raspberry Pi OS (64-bit) | `sudo apt install ./hl2trx-client-linux-x86_64.deb` (or `-arm64`) |
| Other Linux | `hl2trx-client-linux-x86_64.AppImage` (or `-arm64`): make it executable and run it |

macOS asks once each whether it may find devices on your local network (say yes: that's how it reaches the server) and
use the microphone (to transmit your voice). Both are in System Settings, Privacy & Security.

A server is found by itself from hl2trx 0.18 on, if other computers can open its pages (`--https`, as the Linux installer
sets it up). An older one's address can be typed. The app can also be used with the server on the same computer.

## The push-to-talk key

Settings, Push to talk from any program. Pick a key the other program doesn't use (it gets the key too), hold it and watch
the word beside it. It works as the space bar does in the page, on the server window used last. While the settings are
open it doesn't transmit.

It can't be left transmitting: the page lets go if it stops hearing from the app for half a second, and the key is let go of
when the computer sleeps or locks, when the window is minimised or closed, and when you go to another server's window.
It has to be pressed afresh after any of these. The server's own limits are there as always.

On Linux it needs an X11 session: Wayland doesn't let a program see a key pressed in another. (Settings says so.)

## Controllers

USB controllers (ShuttleXpress, ShuttlePRO, PowerMate, the E-Coder, the RC-28, the TM-2) and MIDI ones are set up in the
page: Controllers… in the top bar. On Linux the `.deb` gives whoever is logged in access to the USB ones. With the AppImage, do
it once by hand with the rules in [`linux/`](linux/70-hl2trx-client.rules):

    sudo cp 70-hl2trx-client.rules /etc/udev/rules.d/
    sudo udevadm control --reload

and plug the controller in again.

## What it keeps

One folder: `~/Library/Application Support/hl2trx client`, `%APPDATA%\hl2trx client` or `~/.config/hl2trx client`.
`servers.json` has the servers, the certificate trusted for each and the settings. Removing a server from the list (✕)
removes its password and certificate too. Everything about your station stays on the server.

## Working on it

    npm install
    npm start                     # the app, from here (with its own name and settings folder)
    npm test
    npm run icons                 # after changing the page's icon

`main.js` is the program; `lib/` its parts that need no window, each with tests; `pages/` its own windows;
`page-preload.js` the few things a server's page is given (`web/src/engine/desktop.ts` uses them). The page runs
sandboxed, with no other access to the computer.

`HL2TRX_DESKTOP_DATA=FOLDER` keeps everything in another folder.

    ./package.sh macos            # on a Mac: signed and notarised (UNSIGNED=1: neither, and only the Intel one then runs)
    ./package.sh linux windows    # in Docker on an x86_64 Linux host (BUILD_HOST=host)
    ./package.sh --verify X.dmg   # whether a disk image, and the app in it, are signed and notarised

The downloads go in `dist/out/`. A release makes them when this folder has changed since the last one, which then needs
a new version in `package.json` and `package-lock.json`; otherwise it carries the last one's.
