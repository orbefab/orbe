# MQTT relay on an ESP32-DevKitC

The sketch joins the Wi-Fi network `orbe-lab` and subscribes to `cmd/relay` on the broker `mqtt.orbe.test` with the core's `esp-mqtt` client, so it needs no library. `on` drives GPIO26 high, which closes the relay module's contact and lights an LED from 5 V, and the sketch reports each state on `state/relay`. `orbe set network.mqtt.publish cmd/relay on` sends a command.

```sh
# Rebuild build/ after you put your own network and broker in the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/relay
```

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
