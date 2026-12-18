# Testing Flashbang

## Automated checks

Run these from the repository root. No USB drive or administrator privileges are needed. The last command requires Xvfb, xauth and dbus-run-session.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo test --locked --no-default-features
GTK_A11Y=none xvfb-run -a dbus-run-session -- cargo test --locked --bin flashbang-gui -- --ignored
```

For a local throughput comparison, run the ignored test below. It creates two 256 MiB temporary files, performs a forward and reverse sweep of buffer sizes and removes the files on success. Allow at least 512 MiB of free temporary storage. The copy timing includes sync. The comparison reads warm files, so do not extrapolate its speed to USB hardware.

```sh
cargo test --locked --release --no-default-features --lib benchmark_buffers -- --ignored --nocapture
```

## Before a beta release

Use a disposable removable drive with no valuable data. Disconnect unrelated removable drives and check the destination before each write. Record the distro, kernel, desktop, image size, drive model, connection, build commit and test result.

- [ ] Start both the installed GUI and AppImage. Check keyboard navigation, light and dark themes, long filenames, and display scaling.
- [ ] Confirm the GUI blocks read-only and undersized drives. Cancel the erase dialog and the Polkit prompt separately. Neither should start a write.
- [ ] Unplug the drive before authentication, reconnect another disposable drive and check that a reused path is rejected.
- [ ] Keep a file open on a mounted target. Check that the normal unmount fails and no write begins. Repeat with the image stored on the target.
- [ ] Flash a known-good hybrid Linux ISO. Check writing, sync and verification in order. Check that changing the destination and closing the window are blocked during a transfer.
- [ ] Eject and reconnect the drive. Compare the image-length prefix independently and boot the installer on a test machine. Check that verification failures and disconnects never report success.
- [ ] Repeat with verification disabled. Check that the app still waits for sync. Confirm the AppImage helper is cleaned up after success and after cancelled authentication.

## Performance comparisons

Build each revision in release mode. Alternate runs with the same image, port and drive, allowing the drive to cool down. Record at least three runs per revision. Compare median elapsed time through sync, verification time separately, peak helper RSS and CPU time. Include failures and note cache conditions. A faster progress bar alone is insufficient evidence of a speedup.
