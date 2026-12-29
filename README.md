# Marlow

**Audiobooks for the long way home.**

A free, open-source audiobook player for Nintendo Switch homebrew, written
almost entirely in Rust.

> **Early days.** What is here now is a test build with a plain text screen. It
> plays books and takes uploads, but it does not remember your place yet.

## Works now

- Plays M4B and M4A (AAC-LC, mono or stereo), with chapters
- Add books over Wi-Fi from any browser. A dropped upload carries on where it
  left off.
- Keeps playing with the screen off
- Skip 30 seconds, or by chapter

## Planned

- Remembers your place in every book
- A library with covers, and a proper player screen
- Speed control and a sleep timer
- A QR code for the upload page

## What it won't do

Marlow only plays books without copy protection, and has no tools for removing
it. There are no accounts and no tracking, and your books stay on your SD card.

## Trying it

Build it (below), put `marlow.nro` in `/switch/` on the SD card, and start it
from the homebrew menu. Books live in `/audiobooks/`.

| | |
|---|---|
| Up / Down, A | Pick a book, play it |
| B | Pause |
| Left / Right | 30 seconds back or on |
| L / R | Chapter back or on |
| Y | Uploads on or off |
| X | Screen off; any button wakes it |
| + | Quit |

Press Y, then open the address on the screen in a browser on the same Wi-Fi and
type the PIN. Uploads are not encrypted, so use this at home and not on public
Wi-Fi. The server only runs while uploads are on, and it can only add books to
the audiobook folder.

If you start the homebrew menu from the Album, pressing HOME closes Marlow.

The test build writes speed and battery numbers to `/audiobooks/test-log.txt`.
They stay on the card.

## Building

You need Rust and Docker. devkitPro runs inside the container.

    ./build-switch.sh     # marlow.nro
    cargo test            # the parts that run anywhere

- `core/`: the M4B reader, player and upload server, as `no_std` Rust
- `aac/`: the sound decoder
- `ffi/` + `switch/`: the Switch app, with one C file to set the hardware up
- `pc/`: desktop tools. `marlow-pc check BOOK.m4b` compares our sound with
  ffmpeg's.

## Credits and license

The decoder in `aac/` is from [Symphonia](https://github.com/pdeljanov/Symphonia)
by Philip Deljanov and Kostya Shishkov, changed to run without an operating
system. It stays under the [MPL 2.0](aac/LICENSE). Everything else is
[GPLv3](LICENSE).

The code was written with Claude.
