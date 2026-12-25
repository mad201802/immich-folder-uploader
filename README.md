# Folder Uploader for Immich

A desktop app that uploads a folder tree of photos and videos to your [Immich](https://immich.app) server and turns the folders into albums. It is made for people who don't want to use a command line.

![Album list with a preview strip for each folder](docs/albums.png)

This is an unofficial project. It is not affiliated with Immich.

## What it does

- Takes one or several folders at once, by dialog or drag and drop.
- Proposes one album per folder. You can rename albums, put several folders into one, group by folder level, leave folders out, or put them into a new album you name or one that already exists in Immich.
- Only reads from the source folder. Nothing in it is changed, moved or deleted.
- Counts a file as uploaded only after the server confirms its SHA-1 checksum.
- Shows the speed of every file and of the whole upload. You can change how many files are sent at once (1 to 8) while it runs.
- Can be stopped at any time. The next run skips everything that has already arrived.
- Reconnects by itself when the network drops.
- Lists every file that did not make it, with the reason, and exports that list as CSV.
- Speaks English and German, and follows the light or dark mode of your system.

![Upload screen: speed of each file and in total, number of uploads at once, and albums that gain colour as they are uploaded](docs/upload.png)

## Install

Download the file for your system from the [latest release](../../releases/latest):

- **Windows:** the `.exe` installer. It is not signed, so Windows SmartScreen may warn when you start it: choose "More info", then "Run anyway".
- **Linux (x86-64):** the `.deb` package for Debian and Ubuntu, the `.rpm` package for Fedora, or the `.AppImage`, which you have to make executable first. All need Ubuntu 24.04, Debian 13, Fedora 40 or something equally recent, and a running keyring such as GNOME Keyring or KWallet.

The app asks GitHub once per start whether there is a newer version, shows what is new, and offers to install it. Nothing is installed without your click. The `.deb` and `.rpm` packages ask for your password when they update. Versions up to 0.2.0 cannot do this yet, so update those once by hand.

On first start, enter the address of your server (for example `192.168.1.10:2283`) and an API key. Create the key in Immich with the account that should own the photos, and give it only these permissions:

- `asset.upload`
- `album.read`
- `album.create`
- `albumAsset.create`

The key is stored in the Windows Credential Manager (on Linux, in the system keyring). Settings and known checksums are in `%APPDATA%\io.github.mad201802.folder-uploader-for-immich` (on Linux, in `~/.local/share/io.github.mad201802.folder-uploader-for-immich`).

## Good to know

- The API calls were checked against the source code of Immich v3.0.2 and v4.0.1.
- Immich does not support some old camcorder formats such as `.dv` and `.mod`. The app lists these files but does not upload them.
- A large file that is interrupted starts again from zero.
- Files in the Immich trash are reported separately, because Immich will delete them eventually.
- Albums shared with you are offered only if you may add files to them.
- Previews are shown for JPEG, PNG, WebP, GIF and BMP files up to 20 MB. Other files are uploaded without a preview.
- The app is made mainly for Windows. It is developed on Linux and runs there too.

## Build the Windows installer

Install once:

1. [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/), with "Desktop development with C++" ticked
2. Rust: `winget install --id Rustlang.Rustup`, then `rustup default stable-msvc`
3. [Bun](https://bun.sh)

Then, in this folder:

```powershell
bun install
bun run tauri build
```

The installer is written to `src-tauri\target\release\bundle\nsis\`.

## Development

```sh
bun install
bun run tauri dev
bun run test
cd src-tauri && cargo test && cargo clippy --all-targets
```

One test does a full round trip and needs a real server. It leaves test files and albums behind, so use a separate Immich user:

```sh
IMMICH_TEST_URL=192.168.1.10:2283 IMMICH_TEST_KEY=... cargo test -- --ignored
```

### Release a version

Set `version` in `src-tauri/Cargo.toml`, run `cargo check` there to update `Cargo.lock`, and commit both. Then push a tag with the same version. Its message becomes the release notes, on GitHub and in the app, so write it for users:

```sh
git tag -a v0.1.0 -m "- Albums can be renamed"
git push origin v0.1.0
```

GitHub Actions tests and builds the app for Windows and Linux and publishes the release. To try the build without publishing, start the "Release" workflow by hand.

Installed apps only accept updates signed with the key in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It belongs to the `pubkey` in `src-tauri/tauri.conf.json`. Keep a backup of the private key: GitHub does not show it again, and without it installed apps can never be updated.

### Add a language

Copy `src/locales/en.ts`, translate it, and add it to the list in `src/i18n.ts`. The build fails if a text is missing.

## License

[MIT](LICENSE). The bundled font Hanken Grotesk is under the [SIL Open Font License](public/hanken-grotesk-license.txt).
