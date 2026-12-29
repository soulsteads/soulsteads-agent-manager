# Same executable native desktop preview (Linux)

Ordinary `./build.sh` (or `--headless`) and existing release/container builds remain headless. On Linux `soulsteads-agent-manager app` resolves the private configured Manager port and prints browser/start guidance, without searching for or running a separate desktop helper. Existing owner enrollment, service and foreground console commands remain available.

On a Linux graphical build host, install Rust 1.100, Git, Python 3, native C build tools and GTK 3, WebKitGTK 4.1 (WebKit 2.40+), libsoup 3 and ordinary Tauri development prerequisites. From a clean tracked source checkout, explicitly build or install the same named executable:

```bash
./build.sh --native-desktop --install-dir /absolute/install/bin
```

Use normal Manager install/setup or start the previously prepared foreground console, then run the installed `soulsteads-agent-manager app` from your own graphical session. The app does not start or stop the Manager service or enroll an account for you. There is no bundled browser, Node runtime or second Soulsteads executable. OS WebKit runtime libraries are required by the native build, not the headless build.

The GUI manifest is generated from the ordinary unchanged `Cargo.toml` in a private staged checkout; it uses a separate reviewed GUI `Cargo.lock` and exact provisional shared Platform union `b52cc5b819d23e0af8194ae15b901fdd048addef` with independently pinned Git archive SHA-256. This is a source-build preview pending shared review and native qualification, not a published GUI archive. Existing release pins/assets, default Vault feature, headless lock, and default installer selection are unchanged. Normal source archive/headless builds do not require Git or the GUI dependency. Missing GUI prerequisites fail clearly without installing system packages or silently falling back.

Native macOS integration and published GUI assets require separate qualification. No automatic service or app activation is added.
