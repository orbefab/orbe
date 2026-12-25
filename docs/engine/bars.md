# Accuracy bars

[docs/decisions.md](../decisions.md#accuracy-dec-16-2026) lets a change simplify anything as long as no verdict changes and every held reading stays within the bar. This page gives the reading bar, the ADC bar, the warning-time tolerance and the near band, and the sweep that set each one.

| Number | Value |
| --- | --- |
| Reading bar | 1% of a held reading of 10 mV or 10 µA or more. A reading under that may move by 0.1 mV or 1 µA, and one at a bipolar transistor's base by 0.25 mV. A motor's speed may move by 0.07%, and a decimal value inside a warning by 0.4%. |
| ADC bar | None. A net an ADC reads keeps its value to the microvolt. |
| Warning-time tolerance | 9 ns, and 4 µs for a value that creeps over its limit |
| Near band | 10% of a part's limit. A 0 V limit or a logic threshold takes 10% of the part's supply, and a pin's window 10% of its rail margin. |

## The sweep

The engine at v0.13.0 ran with its solver's tolerances scaled by 10, 100 and 1000. The scale multiplied Newton's `RELTOL` (1e-6), `VNTOL` (1e-9 V) and `ABSTOL` (1e-12 A) in `newton.rs`, and the step's truncation share `SHARE` (1e-7) and its charge floor `CHGTOL` (2e-16 C) in `lte.rs`. Each step ran `scripts/compare-runs.sh --warnings` over the 42 Blocks and the 21 cases of the hard-case pack, against the same engine unscaled. A scale of 1 gave 63 runs the same, so the scaled build changed nothing else.

| Scale | Verdicts changed | Runs with a time moved | Worst warning start move | Worst held reading of 10 mV or 10 µA or more | Worst held reading under that | Worst ADC net move |
| --- | --- | --- | --- | --- | --- | --- |
| 10 | 0 | 10 | 428 ps | 0.57% | 0.13 mV, 41 nA | 9e-16 V |
| 100 | 0 | 9 | 2.32 ns | 1.48% | 0.11 mV, 0.22 µA | 9e-16 V |
| 1000 | 0 | 11 | 9.46 ns | 1.19% | 0.11 mV, 1.25 µA | 9e-16 V |

No step changed a verdict, so 1000 is the loosest step with none. Every number above at that step, and at the steps before it, moved no verdict. Each bar below is the worst of them, rounded down.

The worst held readings came from the pack. At 100 the drain of `motor-pwm-490` read 3.008 V for 2.965 V, and at 1000 a gate source's current in `h-three-phase-resistive` read -1.24 µA for 4 nA. On the Blocks the worst was the motor current of `nano-dc-motor-mosfet`, 0.44% at 1000. That motor's speed moved by at most 0.074%, and a decimal value inside a warning, such as its peak, by at most 0.41%. The worst warning start was `rating.current` on the flyback diode of `pwm-miller-60v-inductive`. The worst time of any kind was the relay contact edge of `nano-relay-led`, which moved by up to 4 µs at 1000.

## Held readings

A held reading is a voltage or current that [docs/decisions.md](../decisions.md#accuracy-dec-16-2026) holds. That is a column of `traces/analog.f64` for a net of the scene, or a board's or a module's header pin, or for a terminal of one of the scene's own parts. A ref with `__` in its part, or more than one in its net, is inside a board or a module, and is detail. A power column is not held. A line an I2C or SPI bus runs on as records, a bit-banged one or a MAX7219 chain's links included, is not held either, since the run holds it at its idle level and checks the bus through its records.

A held reading is read where it is steady, at a trace row where it moves by less than 0.1% of its size from the row before and the row after. Its size is its value, but at least 10 mV or 10 µA. An edge, ripple and a ramp are not steady, so a time that moves an edge does not count against the bar.

## The reading bar

A held reading of 10 mV or 10 µA or more stays within 1% of its value. One under that stays within 0.1 mV or 1 µA of it. The base of a bipolar transistor that is off, behind 100 kΩ, moves by up to 0.24 mV within 12 µs of an edge on its collector, so a reading under 10 mV there has 0.25 mV. The worst at any step was 1.48% and 0.13 mV and 1.25 µA.

A motor's speed stays within 0.07% of its value, and a decimal value inside a warning, such as its peak, within 0.4%. Each is its own worst rounded down, 0.074% and 0.41%. The 1% bar would be too loose for them. The test of `nano-dc-motor-mosfet` brackets its motor's settled speed with 0.9% to spare.

## The ADC bar

A net an ADC reads keeps its value to the microvolt. At every step the five ADC Blocks' nets moved by at most 9e-16 V, one rounding step at 5 V, and no printed value changed. Those nets are linear dividers and sources, which the solver solves exactly at any tolerance.

No bar above that holds. The ATmega328P model converts `floor(Vin × 1024 / Vref)` in whole microvolts. `nano-joystick` at rest reads 2.380532 V of a 4.761064 V `AVCC`, exactly on the edge between codes 511 and 512, and its test expects `x=512`. A move of 1 µV down prints 511. `nano-thermistor` sits 0.005 LSB, 23 µV, from its next code.

## The warning-time tolerance

A warning's start may move by up to 9 ns. Its kind, part and pin may not change, and neither may how many times it is raised. The worst move at any step was 9.46 ns.

A value that creeps over its limit, such as a floating input's drift or an average of power, crosses it at a slope so small that microvolts move the time. Its warning may start up to 4 µs away. The worst was 3.7 µs, on an ATmega328P's floating inputs beside a transistor.

## The near band

A held reading is near its part's limit when its margin to the limit is within 10% of the limit. That is 10 times the reading bar, the least a band may be. A limit of 0 V, such as a capacitor's reverse voltage, and a logic threshold have no size to take a share of, so they take 10% of the part's supply. A test's own threshold has a near band only when it is one-sided. A `<` and a `>` on the same reading whose bounds make a range a reading can sit in, such as `> 5mA` with `< 6mA`, or `>= 36deg` with `<= 36deg`, are a bracket pair, and neither end has a band. A `< 15deg` and a later `> 165deg` make no range, so each is one-sided. A line's edge is near by its wiring and not by a share: it passes, and would fail with twice the wiring the scene gives its net, since the allowance is an estimate good to about that factor, as [engine.md](engine.md#the-edge-check) says.

A pin's window runs from a rail margin under its ground to a rail margin over its supply, 0.3 V or 0.5 V on most parts. A pin driven to its own rail sits 6% to 10% of its supply from that end of the window, so a share of the supply or of the limit would mark nearly every driven pin near. A pin's window takes the share of its rail margin instead. A pin at its rail has all of its margin left.

A pin's floor and ceiling can bound one narrow window, such as a DevKitC module's 3.0 V supply minimum and its 3.6 V maximum, whose bands run from 3.0 V to 3.3 V and from 3.24 V to 3.6 V. Where the two bands overlap, the window splits at its middle. A reading within the reading bar of the middle is near neither end, and each end marks only a reading in its own half. So the module fed 3.3 V is near neither, and one fed 3.1 V is near only its minimum.

The near sweep recorded every rating's closest held approach in each Block's first 2 s and each pack case. A reading counts when it stays within 0.5% of its limit's size for at least 1 ms, so an edge or a spike does not. Of 4,818 ratings, 4,400 on the Blocks, these sat within each share of their limit, of their supply for a 0 V limit, or of their rail margin for a pin's window.

| Within | 1% | 2% | 5% | 10% |
| --- | --- | --- | --- | --- |
| All ratings | 1 | 1 | 6 | 52 |
| On the Blocks | 1 | 1 | 6 | 49 |

Two more were past their limit, the warnings `nano-lcd-st7789` expects. 40 of the 52 are inside a board. A Nano's or an Uno's USB rail sits under its 5.3 V limit 28 times, 9.9% under on 26 runs and 5.7% under on `nano-9v-regulator` and `uno-button-led`, and a DevKitC's module supply sits 10% over its 3.0 V minimum 12 times. 7 are inside a module, such as the joystick's pots at 4.6% under their 5 V limit and the MPU-6050's supply 4.6% under its maximum. 5 are on the scene's own parts. The motor of `nano-dc-motor-mosfet` runs 0.01% under its 6 V limit. The ultrasonic sensor's and the PIR's supplies sit 5.5% and 5.8% over their 4.5 V minimum, and the two DS18B20s' supplies 10% over their 3.0 V minimum. A reading inside a board counts here, but it goes on the build sheet's bench list only when the maker's wiring drives it there.

Of 489 pins on a part with logic thresholds and on a net another part reaches, from 100 ms on, none held within 2% of the supply from a threshold. Five held within 10%. The four column pins of `nano-keypad` read 2.61 V of 4.76 V against a 2.48 V `VIH`, 2.9% of the supply. `nano-aa-pack` reads its pack on `A0` 9.7% of the supply from a threshold. 32 more sit between the thresholds, and 25 of them read half their supply. 18 are the two ends of the on-board LED line on the 9 DevKitC Blocks whose firmware leaves it undriven. 4 are the two ends of `knob-dial`'s two touch lines, and 3 are ADC inputs at mid-scale, where the pin is read as analog. The other 7 are analog pins, the `ISET` pins of five MAX7219s, the contrast pin `V0` of `nano-lcd1602` and `GPIO6` of `knob-dial`, which reads its supply through a divider.
