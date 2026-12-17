# GY-521 MPU-6050 motion sensor on a Nano

A GY-521 module takes VCC from the Nano's 5V and talks I2C on A4 (SDA) and A5 (SCL), with its own 3.3 V regulator and pull-ups. The sketch uses only the Wire library to wake the MPU-6050 at address 0x68 and prints its accelerations in g, its rotation rates in deg/s and its temperature every 200 ms.

`orbe set @imu.accel_x 0.5` or `orbe set @imu.gyro_z 90` moves an axis, and the next line shows it.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/mpu6050` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
