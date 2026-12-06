# GXT Viewer — project plan

A separate, standalone project for viewing GTA2 `.gxt` game text files.

The repository contains **no GTA2 game data**. The user supplies the path to
their own copy of `e.gxt`, another language file, or a `bob_*.gxt` menu file.

## Scope

- Native desktop application built with Rust and `eframe`/`egui`.
- GXT parser with no third-party format dependencies.
- Locked-by-default editing with a warning, optional backup and explicit save.
- Entry list with search and filters, detail view, raw code-unit view and a
  file overview.
- Support for the standard EFIGS language files and the smaller `bob_*` menu
  files.
- Graceful handling of malformed files, missing terminators and unknown codes.
- No game assets, no bundled text, no network access.

## GXT format notes

Header: `GBL` + language byte (`E`, `F`, `G`, `I`, `S` or `J`) + little-endian
`u16` version (`100`).

Chunks start at offset 6:

| Chunk | Layout | Purpose |
|---|---|---|
| `TKEY` | `type[4] + size:u32 + entries` | key table |
| `TDAT` | `type[4] + size:u32 + data` | text data |

Each TKEY entry is 12 bytes: `u32 text_offset` + 8-byte NUL-padded key. The
text offset is relative to the first byte after the TDAT header. Strings are
NUL-terminated UTF-16LE code units. Keys are sorted alphabetically.

Character decoding:

- `0x0A`/`0x0D` become newlines, other values below `0x20` are control codes.
- `0x20`–`0x7E` are ASCII with GTA2's substitutions (`™`, `[`, `\`, `]`, `^`,
  `°`, `` ` ``, `❤`, `◯`, `~`).
- `0x80`–`0xB0` are the extended EFIGS accented characters.
- Values such as `0x00E9` (`é`) are accepted as direct Unicode code points.
- `0x2100`–`0x21FF` at the start of a string are speaker/icon codes. Known
  gang codes are `0x216B` Krishna, `0x216C` Loony, `0x216D` Russian,
  `0x216E` Neutral, `0x2172` Redneck, `0x2173` Scientist, `0x2179` Yakuza and
  `0x217A` Zaibatsu.

Formatting markers:

- `#` toggles the light-blue highlight colour.
- `&` marks the keyboard accelerator for the next character in a menu entry.
- `%s`, `%d` and similar are runtime placeholders and are shown unchanged.
- The `credits` entry is special: `#W`, `#B`, `#C` and `#G` select colours and
  `*` is a line break. The viewer renders that key with its own formatter.
  Mission text keeps the normal `#` toggle behaviour.

## Implementation phases

### Phase 1 — parser (done)

- [x] Standalone `gxt` module: header, TKEY/TDAT validation, keys, strings.
- [x] GTA2 character table, direct Unicode fallback and line breaks.
- [x] Speaker/icon code extraction and community speaker names.
- [x] Plain-text previews and styled runs for `#`/`&`.
- [x] Unit tests use synthetic GXT data, so no game assets are required.
- [x] Malformed headers, bad TKEY sizes, out-of-bounds offsets and missing
      terminators are handled without panicking.
- [x] Validated locally against `e.gxt`, `f.gxt`, `g.gxt`, `i.gxt`, `s.gxt`
      and `bob_e.gxt`.

### Phase 2 — MVP viewer (done)

- [x] Load from argv, path field, native file browser and drag-and-drop.
- [x] Reopen the last successfully loaded file.
- [x] Virtualised entry list for files with thousands of entries.
- [x] Search by key or decoded text.
- [x] Filters for all, dialogue, numeric keys and named keys.
- [x] Formatted text view with highlight and accelerator rendering.
- [x] Raw text view with markers visible.
- [x] Entry metadata, speaker label and raw code-unit hex dump.
- [x] Copy text/key to the clipboard.
- [x] File overview and speaker counts side by side, with language, version and
      block sizes.
- [x] UI smoke test renders every tab with synthetic data.
- [x] CI: fmt, check, clippy, tests.
- [x] Format notes list the text markers (`*`, `#` colours, `&`).

### Phase 3 — polish and publishing (in progress)

- [ ] Language-file comparison view.
- [x] Plain-text/CSV export of all entries via a native save dialog.
- [x] Locked-by-default text editing with an unlock warning.
- [x] Optional pre-edit backup in the git-ignored `backups/` folder.
- [x] Save, revert and unsaved-change prompts.
- [x] GTA2 character-table re-encoding and offset rebuilding for edited text.
- [x] CSV formula neutralization on export.
- [x] Parser limits for file, entry, string and total text size.
- [x] Exclusively created temporary files for atomic saves.
- [x] PS1 `.fxt` support: phrase-dictionary decoder, speaker prefixes, export,
      and editing that rebuilds the phrase table while preserving the character
      table and TKEY key order.
- [x] FXT encoder unit tests plus a local byte-level check against all 13
      shipped PS1 language files (TKEY/CTRN/PHRZ unchanged, key mapping kept).
- [x] GTA1 and GTA London `.FXT` support: inline `[name]` records, EFIGS
      decode/encode, header unmasking, untouched-record preservation and footer
      restoration.
- [x] Japanese GTA1 `.FXT` support: three-byte Shift-JIS escapes decoded to
      Windows-31J, character-boundary record scanning, re-encoding on save,
      and rejection of text the format cannot store. Verified byte-for-byte
      against the shipped `GTA1-JAPANESE.FXT`.
- [x] Bundled Noto Sans JP as a fallback for proportional and monospace text,
      so Japanese GTA2 text and editor input render without system fonts.
- [x] Japanese GTA2 `.gxt` support: 16-bit Shift-JIS (CP932) units decoded to
      Unicode and re-encoded on save. Verified against the shipped `j.gxt`.
- [x] Russian GTA2 fan translation support: keyboard-order dialogue glyphs and
      Windows-1251 menu strings decoded per entry and re-encoded on save.
      Verified against the supplied `r.gxt`.
- [ ] Decide whether `kanji.dat` needs to be read. The GXT text already stores
      the Shift-JIS codes, so the viewer does not currently require it.
- [ ] Validate GTA1/GTA London editing against extracted shipped `.FXT` files.
- [ ] README screenshots.
- [x] Keyboard navigation in the entry list, with open/save/search shortcuts.
- [x] GitHub publication: code-only, no game data, no built binaries.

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

## GitHub checklist

Target repository:

```text
https://github.com/leseman/gta2-gxt-viewer
```

- [x] GitHub CLI authenticated as `leseman`
- [x] Git author identity configured from the GitHub account
- [x] Initial scaffold committed and pushed
- [x] `git ls-files` contains no game assets or binaries
- [x] README explains that the user must supply their own `.gxt` file
- [x] CI passes on a clean clone (fmt, check, clippy, tests)
- [x] inspect the repository in the browser
- [x] optionally make the repository public after the audit
