; A sketch drives a 74HC595 by toggling port pins, as shiftOut does, and never sets the data pin
; as an output: PB4 is SRCLK, PB3 SER, PB0 RCLK, PD2 SRCLR and PD3 OE. A high bit then turns PB3's
; pull-up on, and a low one leaves the line to nothing. It latches 0xF0 and holds.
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
ldi r16,0xF0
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
sbi IO(PORTB),0
2: rjmp 2b
