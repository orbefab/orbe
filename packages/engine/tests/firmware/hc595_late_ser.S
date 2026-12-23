; A sketch drives a 74HC595 by toggling port pins, as shiftOut does, and clocks in three bits
; while its data pin is still an input with no pull-up: PB4 is SRCLK, PB3 SER, PB0 RCLK, PD2 SRCLR
; and PD3 OE. It then shifts a byte, which pushes the three out, and latches. It does it again and
; clears the register with SRCLR before the latch, and a third time with nothing between the bits
; and the latch. A wait of about 40 us follows each latch.
; Data-space addresses, DS40002061B Table 31-1.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTD),2         ; SRCLR high
ldi r16,0x11            ; PB0 and PB4 out
out IO(DDRB),r16
ldi r16,0x0C            ; PD2 and PD3 out, OE low
out IO(DDRD),r16
rcall late
sbi IO(DDRB),3
ldi r16,0x5A
ldi r18,8
1: sbrc r16,7
sbi IO(PORTB),3
sbrs r16,7
cbi IO(PORTB),3
sbi IO(PORTB),4
cbi IO(PORTB),4
lsl r16
dec r18
brne 1b
rcall latch
rcall late
cbi IO(PORTD),2
sbi IO(PORTD),2
rcall latch
rcall late
rcall latch
2: rjmp 2b
; Three bits with SER an input.
late:
cbi IO(DDRB),3
cbi IO(PORTB),3
ldi r18,3
1: sbi IO(PORTB),4
cbi IO(PORTB),4
dec r18
brne 1b
ret
latch:
sbi IO(PORTB),0
ldi r25,210
1: dec r25
brne 1b
cbi IO(PORTB),0
ret
