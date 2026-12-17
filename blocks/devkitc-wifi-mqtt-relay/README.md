# MQTT relay on a DevKitC-1

The sketch joins the Wi-Fi network `orbe-lab` and subscribes to `cmd/relay` on the broker `mqtt.orbe.test` with the core's `esp-mqtt` client, so it needs no library. `on` drives GPIO4 high, which closes the relay module's contact and lights an LED from 5 V, and the sketch reports each state on `state/relay`. `orbe set network.mqtt.publish cmd/relay on` sends a command.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/relay` with the libraries `firmware/NOTICE` names.

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
