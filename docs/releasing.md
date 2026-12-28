# Making a version

1. Write what changed at the top of `CHANGELOG.md`: a heading like `## 0.2.0 · 3 March 2027`, a sentence, and a list. People read this part in Crowl, up to the end of the list. What follows it is for those who fetch the file by hand.
2. Set the version: `cd app && npm version 0.2.0 --no-git-tag-version`, then `version` in `Cargo.toml`, and `cargo check`, which puts it into `Cargo.lock`.
3. Push to `main`, and run [Desktop apps](../.github/workflows/desktop.yml) there by hand. It builds and tries the apps for every system without publishing them, and what it compiles is used again in the next step.
4. `git tag v0.2.0 && git push origin v0.2.0`. The same runs once more. When all of it has passed, the version is published, and every Crowl that is out there finds it within a few hours.

The secrets that sign the Mac app are explained at the top of the workflow.

## How an installed Crowl updates itself

Beside the files of each version lies `crowl.json`, written by `app/list.ts`: the version, what changed, and the name, size and SHA-256 of each file. Crowl reads the newest one a minute after it starts and then every four hours, fetches the file for its computer, and checks it. On a Mac it also has to carry the signature of those who signed the Crowl that runs.

It goes in when somebody presses the button for it, or by itself once no window of Crowl is open and nobody has touched the computer for five minutes. Crowl ends, and a helper (`crates/crowl-engine/src/swap.rs`) puts the new version in its place and opens it. When that one does not come up within three minutes, the helper brings back the one before, and Crowl does not try this version again by itself. On Windows Crowl's own installer does it, and for a `.deb` the system's package manager, which asks for a password: from these there is no way back.

So these have to stay as they are, or the versions out there find no newer one:

- the names of the files, and the form of `crowl.json`;
- the app's name for the system, `com.hydor.crowl`, and the Apple Developer team that signs it.

A version that changes the index so that the one before could not read it has to say that it is up before it does so. After that nobody brings the old one back. The engine sees to it: give the index a new `FORM` in `crates/crowl-core/src/store.rs`, and it says so before it opens an index of an older form.

## Trying it

```sh
cd app
npm run pack                # this version
npm run next -- --mac zip   # the same as version 99.0.0; without --mac zip on other systems
CROWL_APP="$PWD/release/mac-arm64/Crowl.app/Contents/MacOS/Crowl" CROWL_NEXT="$PWD/release-next" npm run test:update
```

It updates a copy of the app from a server on your computer, then offers it a version that does not work. To play that server yourself, start the app with `CROWL_UPDATES=http://127.0.0.1:PORT`. It then asks there for `/latest/download/crowl.json` and `/download/v99.0.0/…`, and only an address on your own computer counts. Every run of Desktop apps tries it as well, everywhere but on the Mac with an Intel chip, which does the same as the other and takes long.
