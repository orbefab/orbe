//! A session opens a scene whose part reads its firmware as blobs: the scene reader's fixture
//! `esp32s3-hello`, the engine's `packages/engine/tests/circuits/esp32s3-hello` as a scene. It
//! plays, and its console starts as the board's did. No fixture commits the ROM, so the test
//! copies it from the folder `packages/engine/scripts/blobs.sh` fills.
