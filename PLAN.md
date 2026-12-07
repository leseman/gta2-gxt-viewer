# GXT-FXT Editor — project plan

**Status: v2.1 released — all scope items complete.**

The final released feature set:

- GTA2 PC `.gxt` viewer/editor: EFIGS, Japanese (`GBLJ` with CP932/Shift-JIS), Russian (`GBLR` keyboard-order + Windows-1251 menus)
- Side-by-side comparison of two GTA2 PC `.gxt` files, aligned by key
- GTA1 / GTA London `.FXT` viewer/editor: EFIGS + Japanese
- GTA2 PlayStation `.FXT` viewer/editor: English version only (non-English PS1 discs use a compressed/integrated text format that differs from the EFIGS/Shift-JIS schemes above)
- Noto Sans JP bundled as CJK fallback
- Locked-by-default editing, backups, atomic save, CSV export
- No game assets in the repo

The repository intentionally does **not** include:
- GTA1/GTA2 game data (`.gxt`, `.fxt`, `.sty`, `.gmp`, `.scr`, audio, video, etc.)
- PS1 non-English `.FXT` (dialogue baked into the executable on those discs)
- The `kanji.dat` font container (Shift-JIS codes are already in the GXT, no font lookup needed)

## Data policy and `.gitignore`

The following are ignored: `/data/`, `/backups/`, `*.gxt`, `*.fxt`, `*.sty`,
`*.gmp`, `*.scr`, `*.sdt`, `*.raw`, `*.wav`, `*.bik`, plus `/target/` and
editor state.

Never commit a file from a GTA2 installation. The viewer reads the user's own
file from an arbitrary path.

## Local run acceptance

From the project directory:

```sh
cargo fmt --check
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
./target/release/gxt-viewer "/path/to/GTA2/data/e.gxt"
```

Also verify the installed binary works outside the repository:

```sh
cargo install --path . --locked
cd ~
gxt-viewer "/path/to/GTA2/data/e.gxt"
```

## GitHub release checklist

- [x] GitHub CLI authenticated as `leseman`
- [x] Git author identity configured from the GitHub account
- [x] Initial scaffold committed and pushed
- [x] `git ls-files` contains no game assets or binaries
- [x] README explains that the user must supply their own `.gxt` file
- [x] CI passes on a clean clone (fmt, check, clippy, tests)
- [x] inspect the repository in the browser
- [x] Create and push v1.1 tag
- [x] Rename the project to GXT-FXT Editor
- [x] Add the side-by-side language comparison view
- [x] Create and push v2.0 tag
- [x] Split the UI module; extend comparison to FXT files and make the
      primary file editable while comparing
- [x] Create and push v2.1 tag

## Credits

- GTA2 is a trademark of Take-Two Interactive.
- Noto Sans CJK (including Japanese) is licensed under SIL OFL 1.1.
- This is an unofficial reverse-engineering and preservation tool.