# Making a version

1. Write what changed at the top of `CHANGELOG.md`: a heading like `## 0.2.0 · 3 March 2027`, a sentence, and a list. People read this part in Crowler, up to the end of the list. What follows it is for those who fetch the file by hand.
2. Set the version: `cd app && npm version 0.2.0 --no-git-tag-version`, then `version` in `Cargo.toml`, and `cargo check`, which puts it into `Cargo.lock`.
3. Push to `main`, and run [Desktop apps](../.github/workflows/desktop.yml) there by hand. It builds and tries the apps for every system without publishing them, and what it compiles is used again in the next step.
4. `git tag v0.2.0 && git push origin v0.2.0`. The same runs once more. When all of it has passed, the version is published, and every Crowler that is out there finds it within a few hours.

The secrets that sign the Mac app are explained at the top of the workflow.

## How an installed Crowler updates itself

Beside the files of each version lies `crowler.json`, written by `app/list.ts`: the version, what changed, and the name, size and SHA-256 of each file. Crowler reads the newest one a minute after it starts and then every four hours, fetches the file for its computer, and checks it. On a Mac it also has to carry the signature of those who signed the Crowler that runs.

It goes in when somebody presses the button for it, or by itself once no window of Crowler is open and nobody has touched the computer for five minutes. Crowler ends, and a helper (`crates/crowler-engine/src/swap.rs`) puts the new version in its place and opens it. When that one does not come up within three minutes, the helper brings back the one before, and Crowler does not try this version again by itself. On Windows Crowler's own installer does it, and for a `.deb` the system's package manager, which asks for a password: from these there is no way back.

So these have to stay as they are, or the versions out there find no newer one:

- the names of the files, and the form of `crowler.json`;
- the app's name for the system, `com.hydor.crowler`, and the Apple Developer team that signs it.

Until version 0.3.0 the app was called Crowl. To the system that is another app, so it cannot put Crowler in its own place. It asks for `crowl.json`, which `app/list.ts` writes, too: from it Crowl shows that it is called Crowler now, and where to fetch it. It asks at the repository's old address, `github.com/algoprog/crowl`, and GitHub forwards that to the new one only for as long as there is no other repository of the old name. So never make one.

A version that changes the index so that the one before could not read it has to say that it is up before it does so. After that nobody brings the old one back. The engine sees to it: give the index a new `FORM` in `crates/crowler-core/src/store.rs`, and it says so before it opens an index of an older form.

## Trying it

```sh
cd app
npm run pack                # this version
npm run next -- --mac zip   # the same as version 99.0.0; without --mac zip on other systems
CROWLER_APP="$PWD/release/mac-arm64/Crowler.app/Contents/MacOS/Crowler" CROWLER_NEXT="$PWD/release-next" npm run test:update
```

It updates a copy of the app from a server on your computer, then offers it a version that does not work. To play that server yourself, start the app with `CROWLER_UPDATES=http://127.0.0.1:PORT`. It then asks there for `/latest/download/crowler.json` and `/download/v99.0.0/…`, and only an address on your own computer counts. Every run of Desktop apps tries it as well, everywhere but on the Mac with an Intel chip, which does the same as the other and takes long.

A Mac asks once for each app whether it may look into the Desktop, Documents and Downloads, and keeps the answer. So only a copy under a name that this Mac does not know shows what everybody sees at their first start:

```sh
ditto release/mac-arm64/Crowler.app /tmp/New.app
/usr/libexec/PlistBuddy -c 'Set :CFBundleIdentifier new.crowler' /tmp/New.app/Contents/Info.plist
codesign --force --deep --sign - /tmp/New.app
open -n --env CROWLER_DATA=/tmp/new-data /tmp/New.app
```

Its window has to be there at once, and the questions come only after the folders were chosen in it.
