# orbe: wifi

A sketch on an ESP32 (`esp32-devkitc-v4`) or an ESP32-S3 (`esp32s3-devkitc-1`, `jc3636k718`) joins Wi-Fi when the scene has `network`. Without it, the sketch's first Wi-Fi call stops the run with `error[chip.unsupported_setting]` and a hint to add one.

## The scene

`network` sits at the top of the scene, beside `parts`.

```jsonc
"network": {
  "time": "2026-03-14T09:26:00Z",
  "aps": {
    "home": { "ssid": "orbe-lab", "password": "breadboard" },
  },
  "hosts": {
    "plain.orbe.test": { "routes": { "GET /config": { "json": { "interval_s": 5 } } } },
    "api.orbe.test": {
      "tls": true,
      "routes": { "POST /readings": { "status": 201, "body": "ok" } },
    },
  },
  "mqtt": { "host": "mqtt.orbe.test", "retained": { "cmd/relay": "off" } },
},
```

- `time` is the UTC clock at t = 0, 2026-01-01T00:00:00Z without it. SNTP answers from it.
- `aps` holds one access point. `ssid` is 1 to 32 bytes. `password` is WPA2, 8 to 63 characters. Leave it out for an open network. `channel` is 1 to 13 (6). `rssi` is the signal every board hears, -100 to -20 dBm (-50). `up` is true by default. `"aps": {}` is a room with no Wi-Fi.
- The sketch keeps its own SSID and password. A wrong password fails to join, as on the bench, and warns `network.join`.
- The router is 192.168.1.1, the gateway, DNS and SNTP server. DHCP gives 192.168.1.100, then .101, in the order boards ask.
- Each board has its own MAC, so each is its own station with its own address. A real chip's MAC comes from the factory. orbe derives one from the chip's place in the scene, the same on every run. A sketch that sets or changes its MAC with `esp_wifi_set_mac` is still read as its board. Two boards on one MAC are one station, as on a real network. The later join takes it over, and only that board reads connected.
- Nothing can open a page or an API the board serves itself, neither orbe, a browser nor another board. The sketch's server starts and waits, so say that the page is not tested, and check it on the bench.
- DNS answers `pool.ntp.org` and the other common time servers, each name in `hosts`, and the `mqtt` host. Any other name is not found and warns `network.dns`.

## Hosts and the broker

- A route key is `METHOD /path`. `status` is 200 by default. The body is `body`, text, or `json`, any JSON value.
- A plain host serves port 80 only. A `tls` host serves HTTPS on 443 only, with TLS 1.2, and resets port 80.
- Use `.test` names. A `.local` name is refused, since mDNS is not served.
- A `tls` host's certificate chains to the Orbe test CA below. Pass it to `setCACert`. Its private key is public, so trust it only in the simulation, never on a real machine or board.
- `mqtt` runs an MQTT 3.1.1 broker on port 1883. `retained` seeds each topic's retained payload, which every new subscription is given, a resubscribe after a drop included. A publish without the retain flag, from orbe or a sketch, leaves the retained payload as it was, as on a real broker. Use the `esp-mqtt` client the core carries, `#include <mqtt_client.h>`. It needs no library, and it connects in its own task, so `loop()` keeps running while the broker answers. A blocking client such as `PubSubClient` stalls the sketch in `connect()`.

```cpp
static const char ORBE_TEST_CA[] =
  "-----BEGIN CERTIFICATE-----\n"
  "MIIDGDCCAgCgAwIBAgIQSC1XDN6ZFIIKDEqP8hNu4TANBgkqhkiG9w0BAQsFADAm\n"
  "MSQwIgYDVQQDDBtPcmJlIFRlc3QgQ0EgKERPIE5PVCBUUlVTVCkwHhcNMjAwMTAx\n"
  "MDAwMDAwWhcNNDkxMjMxMjM1OTU5WjAmMSQwIgYDVQQDDBtPcmJlIFRlc3QgQ0Eg\n"
  "KERPIE5PVCBUUlVTVCkwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQD4\n"
  "FuCnfUxS2euCR1GT+nm8NPflUmtMD59n/9nyXkykMeotth87c0D2soMr+Ji5ZLW+\n"
  "JrwKr+MauA29gdsiuCJo0U9AcBMA22icx8LGQucwQJkkF+xQN63wzkwqCBidNZ3E\n"
  "x+dnYxlipw6gm/nLkp7QqtkkEFB7Gcb5l7ZlrzQ0YjzavaYR7Wu70gYQrscgcRWe\n"
  "KsJjv+Y6CJTS4WScuFJCh0vF6C4ptI6h1/TiZC2OdjD5TV9ZyDCmYGlW8gM40bQX\n"
  "FAfOohXpMtAzUxHkslVXyVk1iU83ZzlGc5ygFKSPiR/o2mMuXO6WeE+6DiSHClgG\n"
  "jI28yaQtOYaE73KHJyWFAgMBAAGjQjBAMA8GA1UdEwEB/wQFMAMBAf8wDgYDVR0P\n"
  "AQH/BAQDAgEGMB0GA1UdDgQWBBSy78Rh/jyzXCaO9VXkPJUv8HE2LzANBgkqhkiG\n"
  "9w0BAQsFAAOCAQEAPXYKBnFEM2hxIUw9M216wTyJuYvM9u/mbDcLvh4yrUfWLeJ9\n"
  "IHpI3vlufRTJWt4O+eGr+jnnIAFO20nVZlm68yK3vOOOOVh9Oo4npuWAKWLnWgg4\n"
  "ufhniT8CYDMMN1UdR5UmWaHzaBj3XQT3wNB04lL6K21Hi8ZdG6VtrLtpjNrFKHtD\n"
  "yRFWKBBlIAwxxiVF8dAYzSp4wm/DLqRtWtNLl2GoKX48W2uTxmvTXk9pPRyAgORn\n"
  "X7joemijqQCrntPt4q3hglYFqCQKC5fbQ7PYd9G61n46ucje4sMOlUoZyk1i4l6t\n"
  "uNTOp7z24/VIpgFyugY0+uOP+ct9I7E1eVPY4w==\n"
  "-----END CERTIFICATE-----\n";
```

## While it runs

- `orbe get network` prints the time, the access point and each board's address.
- `orbe get network.aps.home.up`, `network.http`, `network.http.last.body` and `network.mqtt` read one key. `orbe get network.mqtt cmd/relay` prints a topic's last payload. `orbe get network.mqtt.retained cmd/relay` prints the retained one each new subscriber is given. Each prints `(none)` when the topic has none, and `null` in `--json`.
- `orbe get @board.wifi` prints `connected home 192.168.1.100 -50 dBm` or `disconnected`. Connected means joined with keys and an address, on a chip that is awake with its radio on. It reads `disconnected` as soon as the access point goes down, since it is the network's view. A sketch's `WiFi.status()` follows what its radio hears. A board awake at that moment, such as one sending or receiving, hears the access point's broadcast deauthentication and reads disconnected within milliseconds. A board dozing between beacons misses it and notices only when beacons stop, about 8 s later, as on ESP-IDF.
- `orbe set network.aps.home.up false` takes the access point down and drops every board. `true` brings it back. `orbe set network.aps.home.rssi -80` weakens the signal. `ssid`, `password`, `channel` and `time` are fixed.
- `orbe set network.mqtt.publish cmd/relay on` publishes as the broker, without the retain flag. `orbe set network.mqtt.retain cmd/relay on` sets the flag, so the payload also becomes the retained one. The topic has no `+` or `#`.
- `step` prints network events with the pin edges, such as `network board joined home`. A recorded run writes them to `traces/network.jsonl`.

## Tests

```text
open
step --until @board.wifi connected --timeout 5s
expect @board.wifi.ip 192.168.1.100
step --until network contains "sntp board" --timeout 8s
expect network contains "dns board pool.ntp.org"
step --until network.http.count >= 1 --timeout 5s
expect network.http.last.body contains "temp"
expect network.mqtt state/relay off
```

`network.mqtt <topic> contains <text>` matches part of the last payload.

The lines `network contains` searches are `board joined home`, `board left home reason 15` (a wrong password), `home down`, `home dropped every station reason 3`, `home up`, `dhcp board 192.168.1.100`, `static board 192.168.1.50` (an address the sketch set), `unreachable board 8.8.8.8` (an address past the router, which forwards nothing), `dns board <name> <address>` or `unknown`, `sntp board <time>`, `http board POST https://api.orbe.test/readings 201`, `tls board sent alert <alert> for <host>`, `mqtt board connected as <id>`, `mqtt board sub <topic>`, `mqtt board pub <topic> <payload>` and `mqtt broker pub <topic> <payload>`. A publish with the retain flag ends in `(retained)`, and an empty payload leaves the line ending at the topic.

A join takes about 1 s of simulated time, and an HTTPS request about 1 s more.

## The tested image and the flashed one

The scene's network is not the maker's, so keep two headers beside the sketch. `network_test.h` holds the scene's SSID, password and hosts. `network_maker.h` holds the maker's, and `.gitignore` lists it.

```cpp
#ifdef ORBE_FLASH
#include "network_maker.h"
#else
#include "network_test.h"
#endif
```

Test the image built without the flag. Build the one to flash with `--build-property "compiler.cpp.extra_flags=-DORBE_FLASH"` added to the `arduino-cli compile` line, into another `--output-dir`. The two differ only in those settings, and the bench list of `orbe sheet` says so.

## Blocks

On an ESP32:

- `orbe add esp32-wifi-mqtt-relay` switches a relay from `cmd/relay` and reports on `state/relay`.
- `orbe add esp32-wifi-bme280-sleep` sleeps on batteries and POSTs a BME280 reading each time it wakes.

On an ESP32-S3:

- `orbe add devkitc-wifi-ntp-clock` sets its clock over SNTP and shows the time on an OLED.
- `orbe add devkitc-wifi-bmp280-poster` POSTs BMP280 readings over HTTPS.
- `orbe add devkitc-wifi-mqtt-relay` switches a relay from `cmd/relay` and reports on `state/relay`.
