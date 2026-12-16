# snow-draw-engine

Snow Draw Engine is the shared Rust workspace for the
[Qt](https://github.com/mg-chao/snow_draw_qt) and
[GPUI](https://github.com/mg-chao/snow-draw-gpui) canvases.
It builds independently of both UI toolkits.

Use [snow-draw-engine](crates/snow-draw-engine) for the Rust API. Its supporting
crates implement the geometry, document, model, interaction, editor, display and
scene layers. [snow-draw-engine-c](crates/snow-draw-engine-c) provides the static
library and [C header](crates/snow-draw-engine-c/include/snow_draw_engine.h).

The Rust API enables the `retained` feature by default for GPUI. The Qt canvas
uses viewport patches through the C API and builds without this feature.
Update the C header and Qt callers together. Preserve the saved document,
history and template formats used by Snow Shot.

Run these commands from the workspace root with Rust 1.97.1 or later.

```sh
cargo build --locked -p snow-draw-engine-c
cargo test --locked -p snow-draw-engine -p snow-draw-engine-c annotation_
```

The source and its history were extracted from
[snow-apps](https://github.com/mg-chao/snow-apps/tree/5400a347fcbe0743db157ac5536fb164c6be0186).
See [LICENSE](LICENSE) and [COPYRIGHT](COPYRIGHT) for the Apache-2.0 terms.
