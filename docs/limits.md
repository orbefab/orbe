# What orbe does not simulate yet

Results are for typical parts at room temperature. Your own parts vary a little, so check a real build on the bench too.

## Not simulated yet

- **Bluetooth.**
- **Other ESP32 chips**, such as the classic ESP32 and the ESP32-C3. orbe runs the ESP32-S3.
- **I2S audio, CAN, touch pins and deep sleep on the ESP32-S3.** Light sleep with a timer wakeup runs.
- **Your real network and the internet.** A sketch joins the Wi-Fi network your scene describes, and talks to the web and MQTT servers in it.
- **Batteries running down.** A battery stays fresh for the whole run.
- **Heat.** Parts do not warm up in a run. A part over its power rating gets a warning.
- **Noise, and the start of a servo.** An analog read has no noise of its own, and a servo starts to move with no burst of current.
- **Whether a case fits.** orbe checks the circuit, and leaves the case to you.

## Where orbe tells you

- **On the part's card.** `orbe part <id>` lists what that part leaves out, under "not simulated".
- **In the run.** When a sketch uses something orbe does not simulate, the message names it. On a board's chip the run stops there. On a sensor or display chip it is a warning, and the run goes on.
- **On the build sheet.** `orbe sheet` lists what to look at on the real build, under "Check these on the bench".
