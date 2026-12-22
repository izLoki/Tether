# Vendored egui-wgpu

Upstream `egui-wgpu` 0.36.2 (MIT OR Apache-2.0, https://github.com/emilk/egui), patched so a
lost GPU device is rebuilt instead of panicking. Upstream 0.38.1 still panics.

The changes are marked `Tether patch`: `src/recovery.rs`, `src/winit.rs` and the two staging
buffers in `src/renderer.rs`. Re-apply them when upgrading `eframe`/`egui`.
