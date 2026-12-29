# What orbe does not simulate yet

Results are for typical parts at room temperature, whatever the temperature your scene gives a sensor to read. Your own parts vary a little, so check a real build on the bench too.

## Not simulated yet

- **Bluetooth.**
- **Other ESP32 chips**, such as the ESP32-C3. orbe runs the classic ESP32 and the ESP32-S3.
- **I2S audio, CAN and touch pins on both ESP32 chips**, and the analog outputs (DAC) of the classic ESP32.
- **The classic ESP32's temperature and Hall sensors.** The ESP32-S3's temperature sensor reads the temperature your scene gives.
- **The time an ESP32 takes to read its flash.** A sketch that reads much flash, or runs a piece of code for the first time, takes longer on either real chip.
- **Deep sleep on the ESP32-S3.** Its light sleep with a timer wakeup runs. The classic ESP32 runs both kinds of sleep.
- **Your real network and the internet.** A sketch joins the Wi-Fi network your scene describes, and talks to the web and MQTT servers in it.
- **Batteries running down.** A battery stays fresh for the whole run.
- **Heat.** Parts do not warm up in a run. A part over its power rating gets a warning.
- **Noise, and the start of a servo.** An analog read has no noise of its own, and a servo starts to move with no burst of current.
- **How hard you press.** A press moves the contact, whatever force and travel the real button needs.
- **Every detail of a drawing.** A 3D model may leave out small marks, a loose cable or a small indicator light.
- **Whether a case fits.** orbe checks the circuit, and leaves the case to you.

## Where orbe tells you

- **On the part's card.** `orbe part <id>` lists what that part leaves out, under "not simulated".
- **In the run.** When a sketch uses something orbe does not simulate, the message names it. On a board's chip the run stops there, except that some registers of the ESP32-S3 give a warning and the run goes on. On a sensor or display chip it is a warning, and the run goes on.
- **On the build sheet.** `orbe sheet` lists what to look at on the real build, under "Check these on the bench".
