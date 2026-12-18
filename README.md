# Flashbang

A small native Linux USB image flasher. Choose a disk image, confirm a removable drive, then watch the write, sync and optional byte-for-byte verification in one GTK4/libadwaita window.

**Beta. Flashing destroys data on the selected drive.** Back it up first. A failed or interrupted write can leave a drive unusable until you flash it again. A raw write replaces the image-length prefix of the drive. It does not securely erase the remaining space.

[Download released AppImages](https://github.com/furiousbird55/flashbang/releases) · [Testing guide](TESTING.md) · [License](LICENSE)

This README describes the source tree. Published AppImages may have an older interface and fewer safeguards. Build both binaries together to try the latest code.

## Flash a drive

1. Drop a file onto the window or choose a local, uncompressed `.iso`, `.img` or `.raw` image intended for direct disk writing. Use the publisher’s checksum to check the download.
2. Connect the drive and refresh. Select the destination explicitly, even if only one drive is connected. Check the model, capacity and device path. Flashbang only offers whole disks that Linux reports as removable.
3. Enable **Verify after writing** for a full readback of the image area. It takes extra time and checks that the bytes match the source, not whether the image boots.
4. Choose **Flash**, review the destination, then **Erase and Flash**. Authenticate in the system prompt. Only the helper runs elevated.
5. Keep the drive connected through sync and optional verification. After success, eject it using your desktop before unplugging it.

**Windows installer ISOs** need a separate installer creation workflow. Flashbang currently copies raw bytes. Do not rely on it to make a bootable Windows installer.

## Drive checks

- The GUI checks capacity and read-only state before enabling Flash. The helper rescans and checks the selected disk sequence and size after authentication. It opens the block device exclusively, checks its device number, sequence and capacity, then keeps that handle through verification.
- Flashbang attempts normal unmounts only beneath `/media/`, `/run/media/` and `/mnt/`. It refuses system mounts, active swap and stacked devices. If a volume is busy, close files and terminals on it. Keep the source image on another drive.
- If the drive changes or disappears, refresh and check the destination again. Never choose a target based on a remembered device path alone.
- The GUI displays average throughput and estimated time for the current phase. Buffered writes can run ahead of the hardware. The separate sync phase waits for the OS to complete the write.

## Build from source

Use current stable Rust with Cargo, Linux with disk sequence support (5.15 or newer recommended), util-linux with `lsblk` JSON and `MOUNTPOINTS`, and a desktop Polkit agent. On Ubuntu 24.04 install the native build and runtime dependencies with

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev adwaita-icon-theme librsvg2-common util-linux mount pkexec
git clone https://github.com/furiousbird55/flashbang.git
cd flashbang
cargo build --locked --release --bins
./target/release/flashbang-gui
```

Keep `flashbang` beside `flashbang-gui`. A standalone CLI build skips GTK entirely.

```sh
cargo build --locked --release --no-default-features --bin flashbang
./target/release/flashbang --help
```

## CLI

List devices and check image fit without writing, or test a verified copy to a **new** regular file. The copy command refuses existing files, symlinks and devices.

```sh
./target/release/flashbang /path/to/image.iso
./target/release/flashbang /path/to/image.iso --copy-to ./test-copy.img --verify
```

For a real flash, replace the placeholder with the whole drive you just checked. **This overwrites the drive without another confirmation.** The CLI selects the disk currently at the supplied path when the command runs.

```sh
sudo ./target/release/flashbang /path/to/image.iso --write-device /dev/sdX --yes --verify
```

## Development

- `src/devices.rs` discovers drives and applies destination rules.
- `src/images.rs` records file identity and detects changes.
- `src/flash.rs` handles preparation, device checks, progress, sync and verification.
- `src/writer.rs` contains bounded copy and comparison routines.
- `src/main.rs` implements the CLI and the GUI helper protocol.
- `src/bin/` contains the desktop UI and Polkit launcher.
- `packaging/` contains the desktop entry and icon.

Next priorities are hardware testing, AppImage validation and a separate Windows installer creation mode. That mode should share drive selection and confirmation while keeping partitioning, file extraction, large installation files and boot testing separate from raw copying.

Licensed under the [Mozilla Public License 2.0](LICENSE).
