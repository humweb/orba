# Packaging

```sh
cargo build --profile dist     # the optimised build
orba package                  # a .app in target/package (macOS)
orba package --dmg            # and a disk image to hand out
orba package --dmg --sign "Developer ID Application: Your Name (TEAMID)"
```

`orba package` reads the app's details from `Cargo.toml`:

```toml
[package.metadata.orba]
name = "My App"                    # shown under the icon
identifier = "com.example.my-app"  # unique to the app; never change it once shipped
icon = "assets/icon.png"          # a square PNG, 1024 pixels a side
```

What to know:

- Packaging is macOS only so far. On Windows and Linux, ship the binary from `cargo build --profile dist`.
- Without `--sign`, the app is signed for this machine only: other Macs refuse it until their owner allows it, and each build asks once again for access to the secrets the last one saved ("Always Allow" answers it until the next build). Sign with a Developer ID to hand it out.
- Notarization is not automated.
- The app is built for the kind of Mac it is packaged on.
- A shipping build of a typical app is about 25 MB.
