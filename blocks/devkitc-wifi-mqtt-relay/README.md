# MQTT relay on a DevKitC-1

The sketch joins the Wi-Fi network `orbe-lab` and connects to the MQTT broker `mqtt.orbe.test` with the `esp-mqtt` client that the Arduino-ESP32 core carries, so it needs no library. It subscribes to `cmd/relay`. `on` drives GPIO4 high, which closes the relay module's contact, and `off` drives it low. After each command it publishes the relay's state on `state/relay`.

The relay module runs from the board's 5V pin, and its IN pin takes GPIO4's 3.3 V. Its COM and NO pins switch an LED and a 220 ohm resistor from 5 V.

The scene's `network` key runs the broker, which holds a retained `off` on `cmd/relay`, so the relay starts open. `orbe set network.mqtt.publish cmd/relay on` sends a command, and `orbe get network.mqtt state/relay` reads the last state the board published. `orbe skills get wifi` says what else the network does.

Rebuild `firmware/relay/relay.ino` for `esp32:esp32:esp32s3`. It uses only the core.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
