# Packaging

```sh
cargo build --profile dist     # the optimised build
forge package                  # a .app in target/package (macOS)
forge package --dmg            # and a disk image to hand out
forge package --dmg --sign "Developer ID Application: Your Name (TEAMID)"
```

`forge package` reads the app's details from `Cargo.toml`:

```toml
[package.metadata.forge]
name = "My App"                    # shown under the icon
identifier = "com.example.my-app"  # unique to the app; never change it once shipped
icon = "assets/icon.png"          # a square PNG, 1024 pixels a side
```

What to know:

- Packaging is macOS only so far. On Windows and Linux, ship the binary from `cargo build --profile dist`.
- Without `--sign`, the app is signed for this machine only: other Macs refuse it until their owner allows it, and each build asks again for access to keychain entries the last one saved. Sign with a Developer ID to hand it out.
- Notarization is not automated.
- The app is built for the kind of Mac it is packaged on.
- A shipping build of a typical app is about 25 MB.
