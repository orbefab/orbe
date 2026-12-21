; A sketch drives a 74HC595 by toggling port pins, as shiftOut does: PB4 is SRCLK, PB3 SER,
; PB0 RCLK, PD2 SRCLR and PD3 OE. It latches 0x00, which leaves SER at the low it held, then
; turns SER's pin into an input with its pull-up, as pinMode(INPUT_PULLUP) does, so the line
; rises through the pull-up before any output drove it, and back into an output. Then it
; latches 0x3C, which moves SER, and lets the pull-up lift SER once more. A wait of about
; 40 us follows each step.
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
ldi r16,0x00
rcall msb
rcall wait
rcall lift
ldi r16,0x3C
rcall msb
rcall wait
rcall lift
1: rjmp 1b
; SER's pin an input with its pull-up, then an output again, low.
lift:
cbi IO(DDRB),3
sbi IO(PORTB),3
rcall wait
sbi IO(DDRB),3
cbi IO(PORTB),3
rcall wait
ret
; RCLK low, r16 most significant bit first, RCLK high.
msb:
cbi IO(PORTB),0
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
ret
; About 40 us at 16 MHz.
wait:
ldi r25,210
1: dec r25
brne 1b
ret
