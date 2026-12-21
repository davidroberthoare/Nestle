# Nestle

A desktop tool for designing bent-lamination coffee tables and other shapes.

You draw one or more 2-D side profiles (ribbons of constant thickness). Nestle extrudes them across the table
width, slices that into plywood layers, splits each layer into pieces with staggered seams, and nests the
pieces onto sheets with as little waste as it can.

It is a hobby project and still rough in places. Check your parts before cutting.

<img width="3838" height="2008" alt="image" src="https://github.com/user-attachments/assets/b2d06358-8e1d-4580-82ea-32f429ddc225" />
<img width="2474" height="1840" alt="image" src="https://github.com/user-attachments/assets/f59caf24-87cc-4a65-ae44-3b33350c9ebb" />
<img width="2472" height="1838" alt="image" src="https://github.com/user-attachments/assets/2a6ffb2e-c545-4882-b782-a631d2eb9a20" />


## Install

Download from the [Releases page](https://github.com/davidroberthoare/Nestle/releases/latest). (Until the first
release is published, [build from source](#build-from-source).)

- **Debian / Ubuntu / Mint:** `sudo apt install ./nestle_*_amd64.deb`
- **Other Linux:** unpack `nestle-linux-x86_64.tar.gz` and run `nestle-app`.
- **Windows:** unzip `nestle-windows-x86_64.zip` and run `nestle-app.exe`. The build isn't code-signed, so
  SmartScreen may warn: choose **More info > Run anyway**.
- **macOS:** open the `.dmg` and drag Nestle into Applications. The app isn't notarised: the first time,
  right-click it and choose **Open**, or allow it under **System Settings > Privacy & Security**.

The app can check for updates and install them (a `.deb` install asks for your password) (see [updates](docs/releasing.md#how-updating-works)).

## Using it

1. **Table and sheet:** set the table width, ply thickness and sheet size in the left panel.
2. **Draw the profile** in the **Profile** view, start from **File > New from example**, or use
   **File > Import SVG path as ribbon**. Set corner style, bend radius and wall thickness per ribbon.
   Overlapping ribbons are merged before slicing.
3. **Floor** (optional): **Trim at floor** cuts everything below a line, so all feet are flat and level.
4. **Seams:** pick a layout per ribbon (even, at bends, mid-straights, or manual), or leave it on Auto. No-seam
   zones keep automatic seams out of chosen stretches.
5. **Nest:** press **Nest** (or **Optimize & Nest** when settings are Auto). **Time per nest** and
   **Options** control the search.
6. **Review:** **Sheets** shows the layout, **3D** the finished shape, and **Scenarios** compares saved variants.
7. **Export** sheets as SVG or DXF from the **File** menu.

### Profile view controls

| Action | Control |
| --- | --- |
| Move points | drag (box-select or Shift/Ctrl+click for several) |
| Add / remove a point | double-click / right-click or Delete |
| Pan / zoom | Space+drag or middle-drag / wheel |
| Add a manual seam | Shift+click on the ribbon |
| Paint a no-seam zone | Ctrl+Shift+drag along the ribbon |
| Move the floor | drag the floor line |

Save with Ctrl+S, Save As with Ctrl+Shift+S.

## Command line

`nestle` runs the same engine without a window. `nestle --help` lists the commands, for example:

```sh
nestle optimize table.json --auto-seam --auto-rot --time 20
```

## Build from source

You need a recent stable [Rust](https://rustup.rs). On Linux also:

```sh
sudo apt install libgtk-3-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Then:

```sh
cd rust
cargo run --release -p nestle-app
cargo test --release
```

To build a `.deb` on your own machine, run `packaging/build-deb.sh`.

## Project layout

| Path | Contents |
| --- | --- |
| `rust/crates/nestle-core` | design model, seams, slicing, SVG import, export |
| `rust/crates/nestle-nest` | nesting and the optimizer (built on [sparrow](https://github.com/JeroenGar/sparrow)) |
| `rust/crates/nestle-app` | the desktop app (egui) |
| `rust/crates/nestle-cli` | the command-line tool |
| `rust/crates/nestle-update` | update check and install |

Releases are described in [docs/releasing.md](docs/releasing.md).

## Thanks

Nestle stands on other people's open-source work. Thank you to the authors and contributors of:

| Project | What Nestle uses it for | License |
| --- | --- | --- |
| [sparrow](https://github.com/JeroenGar/sparrow) by Jeroen Gardeyn | the nesting optimizer | MIT |
| [jagua-rs](https://github.com/JeroenGar/jagua-rs) by Jeroen Gardeyn | collision detection behind the nesting | MPL-2.0 |
| [egui / eframe](https://github.com/emilk/egui) by Emil Ernerfeldt and contributors | the desktop interface | MIT or Apache-2.0 |
| [iOverlay](https://github.com/iShape-Rust/iOverlay) | merging and cutting polygons | MIT or Apache-2.0 |
| [earcutr](https://github.com/frewsxcv/earcutr) | filling polygons on screen | ISC |
| [rfd](https://github.com/PolyMeilex/rfd) | native file dialogs | MIT |
| [Serde](https://github.com/serde-rs/serde) | design files | MIT or Apache-2.0 |
| [clap](https://github.com/clap-rs/clap) | the command line | MIT or Apache-2.0 |
| [minisign-verify](https://github.com/jedisct1/rust-minisign-verify), [ureq](https://github.com/algesten/ureq) and [self-replace](https://github.com/mitsuhiko/self-replace) | signed updates | MIT; MIT or Apache-2.0; Apache-2.0 |

And to the [Rust](https://www.rust-lang.org) project and the many smaller crates listed in the `Cargo.toml` files.

## License

Nestle is released under the [MIT License](LICENSE). The projects above keep their own licenses.
