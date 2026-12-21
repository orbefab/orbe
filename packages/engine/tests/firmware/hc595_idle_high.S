; A sketch drives a 74HC595 by toggling port pins, with a clock that idles high: PB4 is SRCLK,
; PB3 SER, PB0 RCLK, PD2 SRCLR and PD3 OE. Each bit is a fall of SRCLK, the bit on SER, and a
; rise. It sets SRCLK high after the pin becomes an output, as digitalWrite after pinMode
; does, a rise that shifts in SER's high, and latches 0x01. It latches 0xA5, then turns SRCLK
; into an input at its idle high, as pinMode(INPUT) does, and back into an output, low, then
; high, a rise that shifts in SER's high again, and latches 0x4B. Then it latches 0x0F and
; holds. A wait of about 40 us follows each step.
; Data-space addresses, DS40002061B Table 31-1.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),0         ; RCLK high
sbi IO(PORTD),2         ; SRCLR high
ldi r16,0x19            ; PB0, PB3 and PB4 out
out IO(DDRB),r16
ldi r16,0x0C            ; PD2 and PD3 out, OE low
out IO(DDRD),r16
sbi IO(PORTB),3         ; SER high
sbi IO(PORTB),4         ; SRCLK to its idle high
rcall wait
cbi IO(PORTB),0
sbi IO(PORTB),0
rcall wait
ldi r16,0xA5
rcall msb
rcall wait
cbi IO(DDRB),4          ; SRCLK an input at its idle high
cbi IO(PORTB),4
rcall wait
sbi IO(DDRB),4          ; an output again, low
sbi IO(PORTB),4         ; then high
rcall wait
cbi IO(PORTB),0
sbi IO(PORTB),0
rcall wait
ldi r16,0x0F
rcall msb
rcall wait
1: rjmp 1b
; RCLK low, r16 most significant bit first, each bit a fall and a rise of SRCLK, RCLK high.
msb:
cbi IO(PORTB),0
ldi r18,8
1: cbi IO(PORTB),4
sbrc r16,7
sbi IO(PORTB),3
sbrs r16,7
cbi IO(PORTB),3
sbi IO(PORTB),4
lsl r16
dec r18
brne 1b
sbi IO(PORTB),0
ret
; About 40 us at 16 MHz.
wait:
ldi r25,210
1: dec r25
brne 1b
ret
