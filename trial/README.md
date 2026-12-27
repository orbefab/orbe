# SD card trial

A Nano and an ESP32-S3 write a log to an SD card with the stock libraries and read it back. `run.py` builds an 8 GB FAT32 card with `mkfs.fat`, runs a sketch on it, then reads the card with `mtools` and checks it with `fsck.fat`, so no code of orbe's checks orbe.

| Case | Board | Library | Bus |
| --- | --- | --- | --- |
| `nano` | Nano | Arduino `SD` 1.3.0 | the card alone |
| `nano-edges` | Nano | Arduino `SD` 1.3.0 | the card alone, every clock edge simulated |
| `nano-sdfat` | Nano | `SdFat` 2.3.0 | the card alone |
| `nano-screen` | Nano | Arduino `SD` 1.3.0 | the card and an ST7789 screen |
| `s3` | ESP32-S3 | `SD` of the ESP32 core 3.3.12 | the card alone |

```sh
cargo build --release -p orbe-engine --features runner --bin orbe-run
arduino-cli compile --fqbn arduino:avr:nano --output-dir trial/build/nano_log trial/nano_log
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir trial/build/s3_log trial/s3_log
python3 trial/run.py nano target/release/orbe-run
python3 trial/run.py s3 target/release/orbe-run
```

`nano-edges` takes over a minute for each simulated second, so give it a stop: `python3 trial/run.py nano-edges target/release/orbe-run 175`.
