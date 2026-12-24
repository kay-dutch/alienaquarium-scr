<h1 align="center">
  <img src="docs/banner.png" alt="Alien Aquarium, a screen saver for macOS and Windows" width="820">
</h1>

<p align="center">
  <a href="./LICENSE"><img alt="License" src="https://img.shields.io/github/license/kay-dutch/alienaquarium-scr?style=for-the-badge&labelColor=0B0612&color=7A2BD0"></a>
  <a href="https://www.rust-lang.org/"><img alt="Rust" src="https://img.shields.io/badge/Rust-0B0612.svg?style=for-the-badge&logo=rust&logoColor=white"></a>
  <a href="https://github.com/kay-dutch/alienaquarium-scr/releases"><img alt="Release" src="https://img.shields.io/github/v/release/kay-dutch/alienaquarium-scr?style=for-the-badge&labelColor=0B0612&color=7A2BD0&label=release"></a>
  <a href="https://github.com/kay-dutch/alienaquarium-scr/actions/workflows/release.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/kay-dutch/alienaquarium-scr/release.yml?style=for-the-badge&labelColor=0B0612&label=build"></a>
  <a href="https://github.com/kay-dutch/alienaquarium-scr/releases"><img alt="Platforms" src="https://img.shields.io/badge/macOS%20%7C%20Windows-screen%20saver-44BB00?style=for-the-badge&labelColor=0B0612"></a>
  <a href="https://patreon.com/k_dutch"><img alt="Patreon" src="docs/patreon.svg"></a>
</p>

<p align="center"><b><a href="https://www.youtube.com/watch?v=p4HbzoYNv6E">▶ Watch the demo on YouTube</a></b></p>

Alien Aquarium is a macOS and Windows screen saver teeming with creatures unlike anything on Earth: jellies, comets, crawling flowers, and colonies that split and merge.

Nothing is hand-drawn. Each creature emerges from thousands of particles following a few simple rules based on the trails left by others—producing forms that grow, evolve, and never appear quite the same way twice.

Alien Aquarium is inspired by [Fluoddity](https://github.com/aphid91/Fluoddity) by aphid91 and its web port, [Fluoddity-Web](https://github.com/aphid91/Fluoddity-Web), by Jesse Gelders. It has been rewritten in Rust as a native GPU-powered screen saver using wgpu: Metal on macOS, and Vulkan or DirectX 12 on Windows.

<img src="docs/panorama.png" alt="Three monitors side by side: one world of round, spined cells across all three screens" width="820">

<sub>One world across three monitors: Heliozoa, two species sharing it.</sub>

<img src="docs/panorama-meadow.png" alt="Three monitors side by side: big flower-like discs in many colours drifting across all three screens" width="820">

<sub>AnemoneMeadow: flower discs trailing filaments among small jellies.</sub>

- **292 worlds.** **193 chosen by eye**: 56 of Fluoddity-Web's presets,
  8 of those aphid91 shows on
  [Fluoddity-Core's page](https://aphid91.github.io/Fluoddity-Core/)
  (Hungry Hungry Hippos, Bubbles, Cilia...), and 129 found by a search over
  the rules, among them ecosystems where two species share one world,
  multicellular creatures, and metamorphoses, where still creatures change
  into others and set off. And **99 simpler ones** in a selection of their
  own: the rest of the presets (all of Fluoddity-Web's 131 and the 12
  Classics ship), and finds that did not make the cut.
- **One world across every monitor**: the screens show their own parts
  of a single simulation that covers the whole desktop. A large single
  organism is brought to the centre of the main screen; elsewhere the
  bodies are framed on the screens' thirds.
- **Palettes**: each world in shades of a colour of its own, in random
  hues from anywhere, or coloured like an
  animal (a tiger, a coral snake, a nudibranch...), or in Fluoddity's
  rainbow.
- **Subtitles**: each world's name as it begins, in Cinzel.
- **Water rings between worlds**: drops fall on the old world, and their
  rings wash it away to bring in the next.

## Performance

Designed to be light on the machine. Alien Aquarium runs at idle process
priority, renders at 60 frames a second by default (30 or 15 in Options
for less), and stops drawing when the displays are off or every window is
covered.

<img src="docs/performance.jpg" alt="Light on the machine: about 23 % of one CPU core at 60 fps, 3.5 ms of GPU time a frame, and no drawing while the displays are off or covered" width="820">

## Installing

Download the latest release from the
[Releases](https://github.com/kay-dutch/alienaquarium-scr/releases) page.

**Windows:** run **AlienAquarium-Setup-*version*.exe**. It installs for
the current user, with no administrator rights needed, and can make Alien
Aquarium the active screen saver. The installer is not code-signed, so
Windows warns that the publisher is unknown: choose **More info → Run
anyway**. The zip (**AlienAquarium-*version*-win64.zip**) holds the bare
`AlienAquarium.scr` instead: right-click it → Install.

**macOS:** unzip **AlienAquarium-*version*-macos.saver.zip** and
double-click `AlienAquarium.saver`; System Settings offers to install it,
then pick Alien Aquarium in System Settings > Wallpaper > Screen Saver.
The bundle is only ad-hoc signed, not notarized, so macOS may refuse it
as from an unidentified developer; clear the quarantine flag first:

```
xattr -dr com.apple.quarantine ~/Downloads/AlienAquarium.saver
```

Each release lists SHA-256 checksums of its files in `SHA256SUMS.txt`.

## Settings

The Options button on macOS, Settings in Windows' Screen Saver Settings:

| | |
|---|---|
| **Play** | **Evolution** (the zoos of the best worlds, evolving: their species mutate, compete and die out), **Showcase** (a quick tour, about ten seconds a world: each of the best followed by a mutating variant of it, then the rest, with two evolution chapters on the way), **Best** (the finds, aphid91's classics, the favourites and the giants, shuffled), **Simple** (the simpler worlds, kept apart), **Giants** (the big single organisms), **Finds**, **All**, or any one world by name, played without end. |
| **Each world** | 1, 2, 3, 5 or 10 minutes (giants get twice as long). |
| **Colours** | Animal palettes, random palettes (hues from anywhere), less random palettes (shades of one colour, the default), time of day (fresh colours in the morning, anything by day, warm in the evening, deep and calm at night) or the rainbow. |
| **Framing** | Where the bodies are placed: on the rising diagonal's thirds, the falling diagonal's, any third, or not moved. |
| **Look** | Glow, or Membranes: bodies' edges lit as skins. |
| **Speed** | Calm, Normal or Lively: how fast the worlds live. |
| **Creature size** | Large, Normal or Fine: how big the creatures show. Fine means more and smaller creatures, and more work for the GPU. |
| **Frame rate** | 15, 30 or 60 fps. |
| **Subtitles** | The name at the start and each world's as it begins. |
| **Screens** | Which monitors show it. |

**Reset** puts every setting back to its default (Evolution, Normal
speed, 60 frames a second...); Save keeps it, Cancel backs out.

The settings live in a small text file:
`~/Library/Application Support/AlienAquarium/settings.toml` on macOS,
`%APPDATA%\AlienAquarium\settings.toml` on Windows. On Windows the log is
`%APPDATA%\AlienAquarium\alien-aquarium.log`; on macOS the screen saver
logs to `~/Library/Logs/AlienAquarium/saver.log`.

## From source

With [Rust](https://rustup.rs) installed (the version is pinned in
`rust-toolchain.toml`):

**macOS:** `scripts/build-mac-saver.sh install` builds
`dist/AlienAquarium.saver` and copies it to `~/Library/Screen Savers`.

**Windows:** `powershell -ExecutionPolicy Bypass -File scripts\build-windows-scr.ps1 -Install`
builds `dist\AlienAquarium.scr` and installs it (to System32 from an
elevated prompt, otherwise to `%LOCALAPPDATA%\AlienAquarium`).

To watch it in a window:

```
cargo run --release -- --window             # one window
cargo run --release -- --test 3             # three windows as three monitors of one desktop
cargo run --release -- --window --preset Orchids
cargo run --release -- --list               # every world's name
```

In a window, Space or → is the next world, ← the previous, `r` starts
the world again, `c` another palette, `t` the trails instead of the
particles, Esc or `q` quits. As a screen saver any input ends it.

To make a video (macOS): record the frames and encode them with
AVFoundation, here the showcase for five minutes in 4K with a fade at the
end:

```
swiftc -O scripts/bgra2mp4.swift -o /tmp/bgra2mp4
cargo run --release -- --record - --play showcase --seed 7 --size 3840x2160 --fps 30 \
  --seconds 300 --fade-out 2 | /tmp/bgra2mp4 3840 2160 30 showcase.mp4 60
```

## Credits

- **[Fluoddity](https://github.com/aphid91/Fluoddity)** by aphid91 and
  **[Fluoddity-Web](https://github.com/aphid91/Fluoddity-Web)** by Jesse
  Gelders (MIT License): the simulation and display shaders, the
  presets, and the logic this project ports to Rust.
- **[Fluoddity-Core](https://github.com/aphid91/Fluoddity-Core)** by
  aphid91 (MIT License): the presets of its page, played as Classics.
- **[Cinzel](https://github.com/NDISCOVER/Cinzel)** by Natanael Gama and
  the Cinzel Project Authors (SIL Open Font License 1.1): the subtitles.
- The screen saver shell (windows, input, priorities, the Windows `.scr`
  conventions, the settings dialog, the macOS bundle and the installer)
  comes from the author's own Matrix Dreams and NoSignal screen savers
  (MIT License).

Alien Aquarium is MIT-licensed (see [LICENSE](LICENSE)). See
[NOTICE](NOTICE) for the third-party notices and licence texts.

## More screen savers

- **[Matrix Dreams](https://github.com/kay-dutch/matrixdreams-scr)**: the
  code rain of the Matrix films, across every monitor.
- **[NoSignal](https://github.com/kay-dutch/nosignal-scr)**: an old analog
  TV warming up, tuning through test cards, snow and ghosting.
