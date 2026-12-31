# Installing Crowler

Crowler runs on macOS 13 and newer, on Windows 10 and 11, and on Linux.

## Which file

| Your computer | File |
|---|---|
| Mac with an Apple chip (M1 and newer) | [Crowler-mac-arm64.dmg](https://github.com/algoprog/crowler/releases/latest/download/Crowler-mac-arm64.dmg) |
| Mac with an Intel chip | [Crowler-mac-x64.dmg](https://github.com/algoprog/crowler/releases/latest/download/Crowler-mac-x64.dmg) |
| Windows | [Crowler-win-x64.exe](https://github.com/algoprog/crowler/releases/latest/download/Crowler-win-x64.exe) |
| Ubuntu, Debian, and systems made from them | [Crowler-linux-amd64.deb](https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-amd64.deb), on ARM [Crowler-linux-arm64.deb](https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-arm64.deb) |
| Any other Linux | [Crowler-linux-x86_64.AppImage](https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-x86_64.AppImage), on ARM [Crowler-linux-arm64.AppImage](https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-arm64.AppImage) |

These are the newest. The [releases page](https://github.com/algoprog/crowler/releases) has every version.

## On a Mac

Open the file and drag Crowler to your applications. The app is signed, and Apple has checked it.

A few apps, such as Messages and Safari, can be read only once you [allow it in the system's settings](readers.md#permission-on-a-mac).

## On Windows

The installer is not signed, so Windows warns of it the first time. Choose "More info", then "Run anyway". New versions come without that.

## On Linux

Take the `.deb` where you can:

- It lets Crowler keep the pages it opens away from the rest of the system.
- It tells the desktop who Crowler is. Under Wayland, only then can its keys work in every app, and the desktop may ask you once whether they should.
- ffmpeg comes with it, which Crowler needs on Linux to look into videos. With the AppImage, install ffmpeg yourself.

**If the keys do nothing,** choose some for the command `crowler` in the settings of your desktop: it opens the search window.

**New versions:** your system asks for your password before it installs a `.deb`. An AppImage updates itself without.

## The first start

Crowler asks what it should search. Then it waits until you press ⌥Space (Alt+Space), and from now on it starts when you log in.

It also downloads the model for its search by meaning, about 360 MB. Things are found by their words in the meantime.

The gear in the search window opens the settings, and so does ⌘, (Ctrl+,). All of them are also in one file, `settings.json`, in [Crowler's folder](scripts.md#over-http).

## New versions

Crowler looks for new versions by itself, and puts them in place while nobody uses it. In the settings you can switch off both this and the start when you log in. [How it updates itself](releasing.md#how-an-installed-crowler-updates-itself) is told step by step.

## What it was tried on

Its windows, keys and files were tried on macOS 15, on Windows Server 2022 and 2025 (the server versions of Windows 10's and 11's desktop), and on Ubuntu 24.04.

What reads other apps and online accounts has only met made-up data so far. The first real account may well show something to mend. When it does, please [say so](https://github.com/algoprog/crowler/issues), and leave out what is private.
