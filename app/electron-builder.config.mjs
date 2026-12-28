// How the app is packed. `bundle.ts` has laid out the engine, the PDF library and the licences before.
// A Mac build is signed when a certificate is given (CSC_LINK, CSC_KEY_PASSWORD) and looked at by Apple ("notarized") when
// an Apple Account is too (APPLE_ID, APPLE_APP_SPECIFIC_PASSWORD, APPLE_TEAM_ID). Without them it runs on the computer that
// made it, which is enough to try it. Either way it runs under the same limits (Apple's hardened runtime).
import { existsSync, renameSync } from 'node:fs'
import { join } from 'node:path'

const signed = !!(process.env.CSC_LINK || process.env.CSC_NAME), allowed = `build/mac/${signed ? 'allowed' : 'allowed-unsigned'}.plist`

/** @type {import('electron-builder').Configuration} */
export default {
  appId: 'com.hydor.crowler',
  productName: 'Crowler',
  copyright: 'Copyright © 2026 Chris Samarinas and the Crowler contributors',
  // a Linux package has to name its home: the repository it is made from, or else its author's page
  extraMetadata: { homepage: process.env.GITHUB_REPOSITORY ? `https://github.com/${process.env.GITHUB_REPOSITORY}` : 'https://algoprog.com' },
  directories: { output: 'release', buildResources: 'build' },
  files: ['out/**', 'package.json', '!**/*.map', '!node_modules/**'],
  extraResources: [{ from: 'bundle/engine', to: 'engine' }, { from: 'bundle/licences', to: 'licences' }, { from: 'build/tray', to: 'tray' }],
  // Electron comes with its licence and Chromium's: they belong with the others
  afterPack: ({ appOutDir, packager }) => {
    const own = packager.getResourcesDir(appOutDir)
    for (const [file, name] of [['LICENSE.electron.txt', 'Electron.txt'], ['LICENSES.chromium.html', 'Chromium.html']]) {
      const at = [own, appOutDir].map(d => join(d, file)).find(p => existsSync(p))
      if (!at) throw new Error(`${file} is not where it was expected`)
      renameSync(at, join(own, 'licences', name))
    }
  },
  // Chromium's own texts; Crowler's are its own
  electronLanguages: ['en', 'en-US'],
  // nothing is built from source, and nothing but the built pages goes in
  npmRebuild: false,
  artifactName: '${productName}-${version}-${os}-${arch}.${ext}',
  electronFuses: {
    runAsNode: false,
    enableCookieEncryption: true,
    enableNodeOptionsEnvironmentVariable: false,
    enableNodeCliInspectArguments: false,
    enableEmbeddedAsarIntegrityValidation: true,
    onlyLoadAppFromAsar: true,
    grantFileProtocolExtraPrivileges: false,
  },
  mac: {
    category: 'public.app-category.productivity',
    target: ['dmg', 'zip'],
    minimumSystemVersion: '13.0',
    hardenedRuntime: true,
    entitlements: allowed,
    entitlementsInherit: allowed,
    ...(signed ? { notarize: !!process.env.APPLE_TEAM_ID } : { identity: '-', notarize: false }),
    extendInfo: {
      // it lives in the menu bar
      LSUIElement: true,
      NSDesktopFolderUsageDescription: 'So that you can find what is on your desktop.',
      NSDocumentsFolderUsageDescription: 'So that you can find your documents.',
      NSDownloadsFolderUsageDescription: 'So that you can find your downloads.',
      NSRemovableVolumesUsageDescription: 'So that you can find what is on this disk.',
      NSNetworkVolumesUsageDescription: 'So that you can find what is on this disk.',
      NSFileProviderDomainUsageDescription: 'So that you can find what is in this cloud folder.',
      // Electron asks for these by itself; Crowler never does
      NSAudioCaptureUsageDescription: null, NSBluetoothAlwaysUsageDescription: null, NSBluetoothPeripheralUsageDescription: null, NSCameraUsageDescription: null, NSMicrophoneUsageDescription: null,
    },
  },
  dmg: { title: 'Crowler', contents: [{ x: 150, y: 200 }, { x: 390, y: 200, type: 'link', path: '/Applications' }], window: { width: 540, height: 380 } },
  win: { target: ['nsis'], icon: 'build/icon.ico' },
  // it is installed for one user, so it needs no program that asks for the administrator
  nsis: { oneClick: true, perMachine: false, deleteAppDataOnUninstall: false, packElevateHelper: false },
  // the older AppImage needs a library that new systems no longer have, and always runs without Chromium's sandbox;
  // this one leaves the sandbox out only where the system does not allow it
  toolsets: { appimage: '1.0.3' },
  linux: { target: ['AppImage', 'deb'], icon: 'build/icons', category: 'Utility', synopsis: 'Finds anything on your computer and in your accounts', maintainer: 'Crowler contributors', desktop: { entry: { Keywords: 'search;find;files;mail;messages;' } },
    // for the windows themselves: an AppImage installs nothing that would tell the desktop which icon is theirs
    extraResources: [{ from: 'build/icons/256x256.png', to: 'icon.png' }],
    // Wayland lets an app listen for keys only when the file it was installed with has the name it gives itself
    syncDesktopName: true },
  // reads the pictures of videos; without it these are found by their names. Until version 0.3.0 Crowler was called Crowl:
  // that package goes when this one comes
  deb: { recommends: ['ffmpeg'], fpm: ['--conflicts=crowl', '--replaces=crowl'] },
}
