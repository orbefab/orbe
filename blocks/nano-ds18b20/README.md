# Two DS18B20 thermometers on a Nano

Two DS18B20 sensors share one 1-Wire bus on D2, with a 4.7k pull-up to 5V, and each takes its VDD from the 5V rail. The sketch uses OneWire 2.3.8 and DallasTemperature 4.0.4 to find both sensors, prints each ROM once, then prints both temperatures every 3 seconds.

`orbe set temperature 37.5` warms the room, and both readings follow by the next conversion.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
