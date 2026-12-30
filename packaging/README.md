# Packaging

| What | Where |
|---|---|
| Desktop entry, AppStream metadata | `data/io.github.cit.Zuki.{desktop,metainfo.xml}` |
| App icon | `data/zuki-logo.png`, installed as `io.github.cit.Zuki.png` (512 px) |
| Arch (AUR package `zuki`) | `packaging/aur/PKGBUILD` |
| Nix | `flake.nix`, `flake.lock`, `nix/package.nix` |

The desktop file name, the icon name and the application id in
`src/main.rs` must stay the same (`io.github.cit.Zuki`), otherwise the
desktop cannot match the window to its icon.

## On every release

1. Before tagging: add a `<release>` entry to the metainfo file and set
   `pkgver` in the PKGBUILD (`pkgrel=1`). Nix reads the version from
   `Cargo.toml`.
2. Tag and push.
3. Update the AUR package.

## AUR

Once: create an account on <https://aur.archlinux.org>, add your public SSH
key there, then

```sh
git clone ssh://aur@aur.archlinux.org/zuki.git aur-zuki
```

For each release, after the tag is on GitHub:

```sh
cp packaging/aur/PKGBUILD aur-zuki/
cd aur-zuki
updpkgsums                        # pacman-contrib; replaces SKIP by the real hash
makepkg -si                       # build, test, install
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO
git commit -m "zuki <version>"
git push origin HEAD:master
```

## Nix

The flake works directly from GitHub; there is nothing to publish.
`nix flake update` moves the pinned nixpkgs forward. LibreOffice is not
included (size); zuki uses `soffice` from the user's `PATH`.
