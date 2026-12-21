# Releasing and updates

## One-time setup

```sh
scripts/setup-update-key.sh
git add rust/crates/nestle-update/update-public-key.pub && git commit -m "Add update public key"
```

This creates a minisign key in `~/.config/nestle-release/`, puts the public half in the source, and stores
the private half as the repository secret `UPDATE_SIGNING_KEY`. Back the private key up. If you lose it,
installed copies will refuse future updates and people must download the new version by hand.

## Each release

1. Make sure CI is green.
2. Bump `version` under `[workspace.package]` in `rust/Cargo.toml`, then run `cargo build` in `rust/` so `Cargo.lock` follows.
3. Add a `## vX.Y.Z` section at the top of `docs/RELEASE_NOTES.md`. It becomes the release description and
   what the app shows.
4. Commit, then tag and push:
   ```sh
   git tag vX.Y.Z
   git push origin main vX.Y.Z
   ```

The **Release** workflow builds all three platforms and publishes only if all succeed. It can be re-run for an
existing tag from the Actions tab. To withdraw a release, delete it and its tag.

## What a release contains

| File | For |
| --- | --- |
| `nestle-linux-x86_64.tar.gz` | Linux, and what the in-app updater installs |
| `nestle_X.Y.Z_amd64.deb` | Debian, Ubuntu, Mint (also what a `.deb` install updates from) |
| `nestle-windows-x86_64.zip` | Windows |
| `nestle-macos-universal.dmg` / `.zip` | macOS (Intel and Apple silicon); the zip is for the updater |
| `SHA256SUMS`, `SHA256SUMS.minisig` | signed checksums |

## How updating works

The app asks GitHub for the latest release at most once a day (switch off under **File**), or when you pick
**File > Check for updates**. It sends nothing about you or your designs. **Download and install** fetches the
platform's archive, checks the signature and checksum, replaces the program and offers to restart.

A `.deb` install is updated through the package manager: the app downloads the new `.deb`, verifies it the
same way, and runs `pkexec dpkg -i`, which asks for your password. Any other copy that the account can't write
to can't replace itself; the app says so, and you download the new version from the release page.
