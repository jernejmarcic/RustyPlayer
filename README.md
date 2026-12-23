# RustyPlayer

RustyPlayer is a TIDAL music player for Linux, written in Rust. It started as my first serious Rust project, a terminal player for local files, and I'm now rebuilding it around streaming.

It has one shared core, and two interfaces on top of it: a graphical one (GUI) that works today, and a terminal one (TUI) that comes next.

> [!NOTE]
> **AI use:** the GUI was vibe coded with Claude. The core was built normally, and the TUI will be built by hand too.

> [!IMPORTANT]
> This is an unofficial project and has nothing to do with TIDAL. It uses TIDAL's private API, so it can stop working at any time. You need your own TIDAL subscription.

## Screenshots

A playlist, with a song playing:

<img src="screenshots/playlist.jpg" alt="RustyPlayer showing a playlist while Paint It, Black plays" width="800"/>

An album, with the queue open:

<img src="screenshots/queue.jpg" alt="RustyPlayer showing an album and the queue" width="800"/>

## Installation

Download the AppImage or the Flatpak from the [latest release](https://github.com/jernejmarcic/RustyPlayer/releases/latest). Both are for 64-bit PCs (x86_64).

### AppImage

```bash
chmod +x RustyPlayer-*.AppImage
./RustyPlayer-*.AppImage
```

### Flatpak

```bash
flatpak install --user RustyPlayer-*.flatpak
flatpak run io.github.jernejmarcic.RustyPlayer
```

It needs the Freedesktop runtime from [Flathub](https://flathub.org/setup), and asks to install it if you don't have it.

### Add your TIDAL client

Before you log in, make a file called `.env` with your TIDAL client ID and secret, in this order:

```
Client_ID=your_client_id
Client_Secret=your_client_secret
```

Where it goes:

- AppImage, or built yourself: `~/.config/rustyplayer/.env`
- Flatpak: `~/.var/app/io.github.jernejmarcic.RustyPlayer/config/rustyplayer/.env`

### Build it yourself

You need [Rust](https://rustup.rs) 1.95 or newer, and these packages:

#### Arch-based distributions (Arch Linux, EndeavourOS, CachyOS, etc.)

```bash
sudo pacman -S --needed base-devel alsa-lib dbus fontconfig libxkbcommon
```

#### Debian-based distributions (Ubuntu, Debian, etc.)

```bash
sudo apt install build-essential pkg-config libasound2-dev libdbus-1-dev libfontconfig-dev libxkbcommon-dev
```

#### Fedora

```bash
sudo dnf install gcc gcc-c++ pkgconf-pkg-config alsa-lib-devel dbus-devel fontconfig-devel libxkbcommon-devel
```

I only use it on Arch-based systems, so tell me if a package is missing for yours.

Then build it:

```bash
git clone https://github.com/jernejmarcic/RustyPlayer.git
cd RustyPlayer
cargo build --release
./target/release/rustyplayer gui
```

## Usage

The first time, it opens TIDAL in your browser and asks you to approve the login. After that it remembers you. The login is saved next to your `.env`.

- Double-click a song to play it, and the rest of the list goes in the queue.
- `+` adds a song to the end of the queue.
- The buttons at the bottom right open the lyrics and the queue. Click a line of the lyrics to jump there.

If you built it yourself: without `gui`, it only plays a test song until you press Ctrl+C. That's where the TUI will be.

## Features

- Streams from TIDAL in the best quality it offers for the song, up to Hi-Res Lossless
- Search for tracks, albums, artists, and playlists
- Your playlists and your favourite tracks, albums, and artists
- Queue with next, previous, seeking, and jumping to any song in it
- Add and remove favourite tracks and albums
- Lyrics that follow the song line by line, or word by word when that's available
- A window coloured by the cover of the song that's playing
- Media keys and song info for the desktop (MPRIS), in the core but not in the GUI yet

## TODO

- [ ] Terminal interface (TUI)
- [ ] Media keys in the GUI
- [ ] Save the login again when TIDAL renews it
- [ ] Shuffle, repeat, and removing songs from the queue
- [ ] Remember the volume

## Limitations

- Linux only for now.
- You need your own TIDAL client ID and secret.
- No offline playback, and it doesn't play local files any more.

## Technical details

| Part | Where | What it does |
|---|---|---|
| Core | `src/core` | Login, TIDAL, playback, the queue, and media keys. It never draws anything |
| GUI | `src/gui` | The window and the lyrics |
| TUI | `src/tui` | Empty for now |

The main libraries:

- [`tidalrs`](https://crates.io/crates/tidalrs) talks to TIDAL
- [`rodio`](https://crates.io/crates/rodio) plays the music
- [`tokio`](https://crates.io/crates/tokio) runs everything that has to wait for the internet
- [`souvlaki`](https://crates.io/crates/souvlaki) handles the media keys and song info
- [`slint`](https://crates.io/crates/slint) draws the GUI

Lyrics come from TIDAL first, then from LRCLIB, NetEase, Kugou, and lyrics.ovh. Those only get the song's title, artist, album, and length.

## Roadmap

- [x] Streaming from TIDAL
- [x] Graphical interface
- [ ] Terminal interface
- [ ] Playing local files again, next to TIDAL
- [ ] Editing playlists
- [ ] Windows and Mac

## Contributing

Contributions are welcome, however brace yourself for the shitstorm that is my code. If you have ideas for improvements or bug fixes, please feel free to raise an issue or something.
