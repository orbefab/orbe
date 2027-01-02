# MQTT relay on a DevKitC-1

The sketch joins Wi-Fi `orbe-lab` and takes `on`/`off` on `cmd/relay` from broker `mqtt.orbe.test` with `esp-mqtt`. `on` drives GPIO4 high to close the relay and light an LED from 5 V, and reports go to `state/relay`. Send commands retained (`orbe set network.mqtt.retain cmd/relay on`) so the broker repeats the last one after a Wi-Fi drop or restart.

Wall power: orbe checks low voltage only. Before wall power goes on the contacts, remove every board wire from them, and have someone qualified wire it.

```sh
# Rebuild build/ after you put your own network and broker at the top of the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/relay
```

`orbe skills get wifi` explains `network`, and `orbe test` runs the tests.
