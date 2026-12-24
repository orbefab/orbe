# MQTT relay on an ESP32-DevKitC

The sketch joins the Wi-Fi network `orbe-lab` and takes `on` and `off` from the topic `cmd/relay` on the broker `mqtt.orbe.test`, with the core's `esp-mqtt` client. `on` drives GPIO26 high, which closes the relay module's contact and lights an LED from 5 V, and the sketch reports each state on `state/relay`. Send commands retained, as `orbe set network.mqtt.retain cmd/relay on` does, so the broker repeats the last one and the relay stays where you put it after a Wi-Fi drop or a restart.

```sh
# Rebuild build/ after you put your own network and broker at the top of the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/relay
```

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
