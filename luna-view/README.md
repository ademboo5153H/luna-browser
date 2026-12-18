# Luna View

A small native Windows image viewer built with Rust and Win32. It opens PNG, JPG/JPEG, WebP, BMP, and ICO files without a browser or WebView process. The decoder runs off the UI thread. Only the current image is kept decoded in memory.

Open a file with the toolbar or `Ctrl+O`, drop an image onto the window, or pass an image path to `luna-view.exe`. Use `Left`/`Right` to move through supported images in the same folder, the mouse wheel to zoom at the pointer, and drag to pan. `F` fits the image, `1` shows actual pixel size, and `Ctrl+C` copies it.

Transparent pixels are composited over a subtle checkerboard for viewing and copied as an opaque bitmap. Images above 50 megapixels are rejected to limit memory use. Large images still require memory proportional to their pixel count; the app does not promise a fixed RAM footprint or fixed opening time for every file.

Build with `cargo build --release` from this directory. The standalone executable is `target/release/luna-view.exe`.
